//! Dedicated "GGD Aggressive Rock" plugin identity over the KONTRA shell.
use kontra_plugin::{KontraParams, SinglePlugin};
use moose::prelude::*;

pub struct AggressiveRockProfile;

impl kontra_plugin::SingleProfile for AggressiveRockProfile {
    const CONFIG: &'static str = "aggressive-rock.json";
}

moose::plugin! {
    plugin: SinglePlugin<AggressiveRockProfile>,
    params: KontraParams,
    tasks: [kontra_plugin::Tick]
}
