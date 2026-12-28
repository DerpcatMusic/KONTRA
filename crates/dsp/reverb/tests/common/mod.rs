use kontra_dsp_reverb::Space;

pub fn check_reset(mut space: Space, rate: u32) {
    // End off a block boundary with nonzero input in the filters and pending FIFO.
    let mut io = vec![[0.5, -0.25]; rate as usize / 3 + 1];
    space.process(&mut io);
    assert!(io.iter().flatten().any(|x| x.abs() > 1e-5));
    space.reset();
    io.fill([0.0; 2]);
    for block in io.chunks_mut(127) {
        space.process(block);
    }
    assert!(
        io.iter().all(|frame| *frame == [0.0; 2]),
        "tail at {rate} Hz"
    );
}
