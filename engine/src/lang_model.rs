// Written by engine/langid/train.py: do not edit. The network's weights are in langid.bin.

/// Above this chance of Spanish a line is Spanish, tuned on held-out lines.
pub const THRESHOLD: f32 = 0.5;
/// The labelled test lines: how many right, how many read in Spanish wrongly (lang.rs's test).
#[allow(dead_code)]
pub const TEST_RIGHT: usize = 1471;
#[allow(dead_code)]
pub const TEST_TOTAL: usize = 1500;
#[allow(dead_code)]
pub const TEST_WRONG_SPANISH: usize = 11;
