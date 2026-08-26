//! The microphones of this Mac.

use objc2_av_foundation::{
    AVCaptureDevice, AVCaptureDeviceDiscoverySession, AVCaptureDevicePosition,
    AVCaptureDeviceTypeExternal, AVCaptureDeviceTypeMicrophone, AVMediaTypeAudio,
};
use objc2_foundation::{NSArray, NSString};

/// Which microphone to record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Microphone {
    /// The one chosen in System Settings.
    Default,
    /// One of `microphones`, by its ID.
    Device(String),
}

impl Microphone {
    /// Whether it is connected.
    pub fn exists(&self) -> bool {
        // SAFETY: plain lookups.
        unsafe {
            match self {
                Self::Default => AVMediaTypeAudio
                    .and_then(|audio| AVCaptureDevice::defaultDeviceWithMediaType(audio))
                    .is_some(),
                Self::Device(id) => {
                    AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(id)).is_some()
                }
            }
        }
    }
}

/// The connected microphones, each with its ID and name.
pub fn microphones() -> Vec<(String, String)> {
    // SAFETY: plain lookups.
    unsafe {
        let types = [AVCaptureDeviceTypeMicrophone, AVCaptureDeviceTypeExternal];
        let session =
            AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
                &NSArray::from_slice(&types),
                AVMediaTypeAudio,
                AVCaptureDevicePosition::Unspecified,
            );
        let devices = session.devices();
        let devices = devices.iter();
        devices
            .map(|d| (d.uniqueID().to_string(), d.localizedName().to_string()))
            .collect()
    }
}
