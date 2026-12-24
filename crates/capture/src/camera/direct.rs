//! Takes the pictures straight from a camera, with Core Media I/O.
//!
//! AVFoundation sends every picture through the video effects of macOS, even if none of them is on.
//! That takes about 80 MB, and stops the pictures for seconds while the graphics chip is busy.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex};

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{CFArray, CFRetained, CFString};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMSimpleQueue, CMVideoFormatDescriptionGetDimensions,
};

use super::Sink;

/// Which property of an object is meant.
#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

type Altered = unsafe extern "C-unwind" fn(u32, *mut c_void, *mut c_void);

#[link(name = "CoreMediaIO", kind = "framework")]
unsafe extern "C-unwind" {
    fn CMIOObjectGetPropertyDataSize(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn CMIOObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        used: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn CMIOObjectSetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> i32;
    fn CMIOStreamCopyBufferQueue(
        stream: u32,
        altered: Option<Altered>,
        context: *mut c_void,
        queue: *mut *mut CMSimpleQueue,
    ) -> i32;
    fn CMIODeviceStartStream(device: u32, stream: u32) -> i32;
    fn CMIODeviceStopStream(device: u32, stream: u32) -> i32;
}

const SYSTEM: u32 = 1;
const DEVICES: &[u8; 4] = b"dev#";
const DEVICE_ID: &[u8; 4] = b"uid ";
const STREAMS: &[u8; 4] = b"stm#";
const FORMAT: &[u8; 4] = b"pft ";
const FORMATS: &[u8; 4] = b"pfta";

fn address(selector: &[u8; 4]) -> Address {
    Address {
        selector: u32::from_be_bytes(*selector),
        scope: u32::from_be_bytes(*b"glob"),
        element: 0,
    }
}

/// The numbers of the objects in a property.
fn numbers(object: u32, selector: &[u8; 4]) -> Vec<u32> {
    let address = address(selector);
    let mut size = 0;
    // SAFETY: the list has room for as many bytes as it says.
    unsafe {
        CMIOObjectGetPropertyDataSize(object, &address, 0, ptr::null(), &mut size);
        let mut all = vec![0u32; size as usize / size_of::<u32>()];
        let mut used = 0;
        let data = all.as_mut_ptr().cast();
        CMIOObjectGetPropertyData(object, &address, 0, ptr::null(), size, &mut used, data);
        all.truncate(used as usize / size_of::<u32>());
        all
    }
}

/// An object of Core Foundation in a property.
///
/// # Safety
/// `T` has to be the type that Core Media I/O documents for the property.
unsafe fn object<T: objc2_core_foundation::Type>(
    object: u32,
    selector: &[u8; 4],
) -> Option<CFRetained<T>> {
    let mut found: *mut T = ptr::null_mut();
    let (size, mut used) = (size_of::<*mut T>() as u32, 0);
    let data = (&raw mut found).cast();
    // SAFETY: there is room for one pointer, and the caller owns what it points to.
    unsafe {
        let address = address(selector);
        CMIOObjectGetPropertyData(object, &address, 0, ptr::null(), size, &mut used, data);
        NonNull::new(found).map(|found| CFRetained::from_raw(found))
    }
}

/// Gets the pictures of one camera that is on.
struct Feed {
    stream: u32,
    buffers: CFRetained<CMSimpleQueue>,
    queue: DispatchRetained<DispatchQueue>,
    sink: Arc<Sink>,
}

// SAFETY: a `CMSimpleQueue` may be used from two threads at once, one for each end.
unsafe impl Send for Feed {}
// SAFETY: see above. Only `queue` takes something out.
unsafe impl Sync for Feed {}

impl Feed {
    fn next(&self) -> Option<CFRetained<CMSampleBuffer>> {
        // SAFETY: the queue of a video stream holds these, and whoever takes one out owns it.
        unsafe {
            let sample = self.buffers.dequeue().cast::<CMSampleBuffer>().cast_mut();
            NonNull::new(sample).map(|sample| CFRetained::from_raw(sample))
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        while self.next().is_some() {}
    }
}

/// The cameras that are on. The callback finds its own here, because it may still be running when
/// a camera stops.
static FEEDS: Mutex<Vec<Arc<Feed>>> = Mutex::new(Vec::new());

/// Core Media I/O calls this on a thread of its own when there is a new picture.
unsafe extern "C-unwind" fn altered(stream: u32, _: *mut c_void, _: *mut c_void) {
    let feeds = FEEDS.lock().unwrap();
    if let Some(feed) = feeds.iter().find(|feed| feed.stream == stream) {
        let feed = feed.clone();
        feed.queue.clone().exec_async(move || {
            while let Some(sample) = feed.next() {
                autoreleasepool(|_| feed.sink.take(&sample));
            }
        });
    }
}

/// A camera that can be used without AVFoundation.
pub struct Direct {
    device: u32,
    stream: u32,
    format: CFRetained<CMFormatDescription>,
}

// SAFETY: a description of a format never changes.
unsafe impl Send for Direct {}
// SAFETY: see above.
unsafe impl Sync for Direct {}

impl Direct {
    /// The camera with this ID, if it has the format that AVFoundation describes like `wanted`.
    pub fn find(id: &str, wanted: &CMFormatDescription) -> Option<Self> {
        let is_wanted = |format: &CMFormatDescription| {
            // SAFETY: plain reads of formats of videos.
            unsafe {
                let size = CMVideoFormatDescriptionGetDimensions(format);
                let other = CMVideoFormatDescriptionGetDimensions(wanted);
                format.media_sub_type() == wanted.media_sub_type()
                    && (size.width, size.height) == (other.width, other.height)
            }
        };
        let device = numbers(SYSTEM, DEVICES).into_iter().find(|device| {
            // SAFETY: the ID is a string.
            let own = unsafe { object::<CFString>(*device, DEVICE_ID) };
            own.is_some_and(|own| own.to_string() == id)
        })?;
        numbers(device, STREAMS).into_iter().find_map(|stream| {
            // SAFETY: a list of formats.
            let formats = unsafe {
                CFRetained::cast_unchecked::<CFArray<CMFormatDescription>>(object::<CFArray>(
                    stream, FORMATS,
                )?)
            };
            let format = formats.iter().find(|format| is_wanted(format))?;
            Some(Self {
                device,
                stream,
                format,
            })
        })
    }

    /// Sends all pictures to `sink` from now on. Takes a moment.
    pub fn start(&self, queue: DispatchRetained<DispatchQueue>, sink: Arc<Sink>) {
        let format: *const CMFormatDescription = &*self.format;
        let size = size_of_val(&format) as u32;
        let mut buffers = ptr::null_mut();
        // SAFETY: the format is one of the stream's own, and the caller owns the queue it gets.
        unsafe {
            let data = (&raw const format).cast();
            CMIOObjectSetPropertyData(self.stream, &address(FORMAT), 0, ptr::null(), size, data);
            CMIOStreamCopyBufferQueue(self.stream, Some(altered), ptr::null_mut(), &mut buffers);
            let Some(buffers) = NonNull::new(buffers) else {
                return;
            };
            FEEDS.lock().unwrap().push(Arc::new(Feed {
                stream: self.stream,
                buffers: CFRetained::from_raw(buffers),
                queue,
                sink,
            }));
            CMIODeviceStartStream(self.device, self.stream);
        }
    }

    pub fn stop(&self) {
        let mut buffers = ptr::null_mut();
        // SAFETY: without a function, nothing is called anymore. The caller owns the queue it gets.
        unsafe {
            CMIODeviceStopStream(self.device, self.stream);
            CMIOStreamCopyBufferQueue(self.stream, None, ptr::null_mut(), &mut buffers);
            drop(NonNull::new(buffers).map(|buffers| CFRetained::from_raw(buffers)));
        }
        let mut feeds = FEEDS.lock().unwrap();
        feeds.retain(|feed| feed.stream != self.stream);
    }
}
