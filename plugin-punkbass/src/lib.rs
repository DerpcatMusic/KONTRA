//! Dedicated "PunkBass" plugin identity over the KONTRA shell.
use kontra_plugin::{KontraParams, SinglePlugin};
use moose::prelude::*;

pub struct PunkBassProfile;

impl kontra_plugin::SingleProfile for PunkBassProfile {
    const CONFIG: &'static str = "punkbass.json";
}

moose::plugin! {
    plugin: SinglePlugin<PunkBassProfile>,
    params: KontraParams,
    tasks: [kontra_plugin::Tick]
}
