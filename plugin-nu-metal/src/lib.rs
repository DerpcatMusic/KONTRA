//! Dedicated "GGD Nu Metal" plugin identity over the KONTRA shell.
use moose::prelude::*;
use kontra_plugin::{KontraParams, SinglePlugin};

pub struct NuMetalProfile;

impl kontra_plugin::SingleProfile for NuMetalProfile {
    const CONFIG: &'static str = "nu-metal.json";
}

moose::plugin! {
    plugin: SinglePlugin<NuMetalProfile>,
    params: KontraParams,
    tasks: [kontra_plugin::Tick]
}
