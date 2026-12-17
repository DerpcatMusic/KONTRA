//! Dedicated "GGD Pop Punk" plugin identity over the KONTRA shell.
use kontra_plugin::{KontraParams, SinglePlugin};
use moose::prelude::*;

pub struct PopPunkProfile;

impl kontra_plugin::SingleProfile for PopPunkProfile {
    const CONFIG: &'static str = "pop-punk.json";
}

moose::plugin! {
    plugin: SinglePlugin<PopPunkProfile>,
    params: KontraParams,
    tasks: [kontra_plugin::Tick]
}
