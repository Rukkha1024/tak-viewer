pub(super) const STEP: &str = "Downloading…";
pub(super) const NETWORK: &str = "The download did not finish. Check the internet and try again.";
pub(super) const INVALID_RELEASE: &str = "The new version is not ready yet. Try again later.";
pub(super) const PACKAGE: &str = "The downloaded file is damaged. Your viewer was not changed.";
#[cfg(any(windows, test))]
pub(super) const WRONG_VERSION: &str = PACKAGE;
pub(super) const LOCATION: &str =
    "This folder cannot be changed. Move the viewer to another folder.";
pub(super) const NAME: &str = "Name this file tak_viewer.exe and try again.";
pub(super) const REPLACE: &str =
    "The new viewer could not be put in place. Your viewer was not changed. See the update log.";
pub(super) const RECOVERY: &str = "The update failed. Check the viewer and see the update log.";
pub(super) const LOCKED: &str = "Another viewer is updating. Try again later.";
pub(super) const LOG: &str = "The update log could not be saved.";
pub(super) const CURRENT: &str = "The viewer version could not be checked. See the update log.";
