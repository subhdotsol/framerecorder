//! The microphones of this Mac, and the permission to use them.

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVCaptureDeviceDiscoverySession,
    AVCaptureDevicePosition, AVCaptureDeviceTypeExternal, AVCaptureDeviceTypeMicrophone,
    AVMediaTypeAudio,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicrophonePermission {
    Allowed,
    NotAsked,
    /// Only the user can change this, in System Settings.
    Refused,
}

pub fn microphone_permission() -> MicrophonePermission {
    // SAFETY: a plain lookup.
    let status = unsafe {
        AVMediaTypeAudio.map(|audio| AVCaptureDevice::authorizationStatusForMediaType(audio))
    };
    match status {
        Some(AVAuthorizationStatus::Authorized) => MicrophonePermission::Allowed,
        Some(AVAuthorizationStatus::NotDetermined) => MicrophonePermission::NotAsked,
        _ => MicrophonePermission::Refused,
    }
}

/// Asks the user for the microphone. `answer` runs on another thread.
///
/// The app needs `NSMicrophoneUsageDescription` in its Info.plist, or macOS ends it.
pub fn request_microphone(answer: impl Fn(bool) + Send + 'static) {
    let answer = RcBlock::new(move |allowed: Bool| answer(allowed.as_bool()));
    // SAFETY: the block takes what this method documents.
    unsafe {
        if let Some(audio) = AVMediaTypeAudio {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &answer);
        }
    }
}
