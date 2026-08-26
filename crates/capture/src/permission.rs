//! The permissions for the microphone and the camera.

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sense {
    Microphone,
    Camera,
}

impl Sense {
    fn media(self) -> Option<&'static AVMediaType> {
        // SAFETY: constants.
        unsafe {
            match self {
                Self::Microphone => AVMediaTypeAudio,
                Self::Camera => AVMediaTypeVideo,
            }
        }
    }

    pub fn permission(self) -> Permission {
        // SAFETY: a plain lookup.
        let status = self
            .media()
            .map(|media| unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) });
        match status {
            Some(AVAuthorizationStatus::Authorized) => Permission::Allowed,
            Some(AVAuthorizationStatus::NotDetermined) => Permission::NotAsked,
            _ => Permission::Refused,
        }
    }

    /// Asks the user. `answer` runs on another thread.
    ///
    /// The app has to say what for in its Info.plist, or macOS ends it.
    pub fn request(self, answer: impl Fn(bool) + Send + 'static) {
        let answer = RcBlock::new(move |allowed: Bool| answer(allowed.as_bool()));
        if let Some(media) = self.media() {
            // SAFETY: the block takes what this method documents.
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &answer);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Allowed,
    NotAsked,
    /// Only the user can change this, in System Settings.
    Refused,
}
