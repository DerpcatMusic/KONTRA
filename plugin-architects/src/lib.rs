//! Dedicated "GGD Architects" plugin identity over the KONTRA shell.
use kontra_plugin::{KontraParams, SinglePlugin};
use moose::prelude::*;

pub struct ArchitectsProfile;

impl kontra_plugin::SingleProfile for ArchitectsProfile {
    const CONFIG: &'static str = "architects.json";
}

moose::plugin! {
    plugin: SinglePlugin<ArchitectsProfile>,
    params: KontraParams,
    tasks: [kontra_plugin::Tick]
}
