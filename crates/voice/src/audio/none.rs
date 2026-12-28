//! Systems without voice chat audio yet.

use super::{Devices, OnFrame, OnTrouble, Pull, Stream};

struct Silent;

impl Stream for Silent {}

pub fn devices() -> Result<Devices, String> {
    Ok(Devices::default())
}

pub fn open_input(_device: Option<&str>, _on_frame: OnFrame, on_trouble: OnTrouble) -> Box<dyn Stream> {
    silent(on_trouble)
}

pub fn open_output(_device: Option<&str>, _pull: Pull, on_trouble: OnTrouble) -> Box<dyn Stream> {
    silent(on_trouble)
}

fn silent(mut on_trouble: OnTrouble) -> Box<dyn Stream> {
    on_trouble("Voice chat isn't available in this version.".into());
    Box::new(Silent)
}
