//! How a plan's saved mute and solo silence its buses at start.
#![allow(clippy::indexing_slicing)] // tests index fixed, known-sized plans

use kontra_ir as ir;
use kontra_plan::{Bus, Plan};

/// A plan of `n` extra buses after Main, each a copy of Main renamed.
fn plan_with(n: usize) -> Plan {
    let mut plan = Plan::new(Vec::new(), 1);
    let main = plan.buses[0].clone();
    for i in 0..n {
        plan.buses.push(Bus {
            name: format!("Bus {}", i + 1),
            ..main.clone()
        });
    }
    plan
}

fn send_to(bus: usize) -> ir::BusSend {
    ir::BusSend {
        bus,
        level: 1.0,
        post_fader: true,
        ..ir::BusSend::DEFAULT
    }
}

#[test]
fn a_soloed_bus_keeps_its_send_chain_heard_and_silences_the_rest() {
    // Source -> effect return -> second return; one unrelated bus.
    let mut plan = plan_with(4);
    let (source, ret, ret2, other) = (1, 2, 3, 4);
    plan.buses[source].solo = true;
    plan.buses[source].sends.push(send_to(ret));
    plan.buses[ret].sends.push(send_to(ret2));
    let silenced = plan.silenced_buses();
    assert_eq!(silenced.len(), plan.buses.len());
    for heard in [source, ret, ret2] {
        assert!(!silenced[heard], "bus {heard} is on the soloed chain");
    }
    assert!(silenced[other], "an unrelated bus is silenced by the solo");
    assert!(silenced[0], "Main's own groups are not soloed");
}

#[test]
fn without_solo_only_muted_buses_are_silent_and_mute_beats_solo() {
    let mut plan = plan_with(3);
    plan.buses[2].muted = true;
    let silenced = plan.silenced_buses();
    for (i, s) in silenced.iter().enumerate() {
        assert_eq!(*s, plan.buses[i].muted, "bus {i}");
    }
    plan.buses[2].solo = true;
    assert!(plan.silenced_buses()[2], "a muted soloed bus stays silent");
}
