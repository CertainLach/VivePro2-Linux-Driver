use vive_hid::HmdStatus;

#[derive(Default)]
pub struct HmdAudioKeys;

impl HmdAudioKeys {
	pub fn update(&mut self, _buttons: HmdStatus) {}
}
