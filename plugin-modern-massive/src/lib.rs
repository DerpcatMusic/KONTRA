//! Dedicated "GGD Modern & Massive" plugin identity over the KONTRA shell.
use moose::prelude::*;
use kontra_plugin::{KontraParams, SinglePlugin};

pub struct ModernMassiveProfile;

impl kontra_plugin::SingleProfile for ModernMassiveProfile {
    const CONFIG: &'static str = "modern-massive.json";
}

moose::plugin! {
    plugin: SinglePlugin<ModernMassiveProfile>,
    params: KontraParams,
    tasks: [kontra_plugin::Tick]
}
