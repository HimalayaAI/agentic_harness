//! Loading a model when memory is short makes things worse: the graphics
//! driver can't get its share, the model lands in RAM instead, and the system
//! starts killing programs. So HAL looks first, frees models that sit idle,
//! waits a while, and then says no.

const MIB: u64 = 1 << 20;
/// For everything else on the machine.
const KEEP_MIB: u64 = 1024;
/// With less than this free, a loaded model's caches have to go.
pub const LOW_MIB: u64 = 3072;
/// What a model on the graphics card still takes in RAM.
const GPU_SHARE_MIB: u64 = 1024;
/// What a helper and the commands it runs may take.
const HELPER_MIB: u64 = 1536;

/// Free RAM; None where the system doesn't say.
pub fn available_mib() -> Option<u64> {
    // For tests.
    if let Ok(v) = std::env::var("HAL_MEMORY_FREE_MIB") {
        return v.parse().ok();
    }
    let t = std::fs::read_to_string("/proc/meminfo").ok()?;
    let l = t.lines().find(|l| l.starts_with("MemAvailable:"))?;
    Some(l.split_whitespace().nth(1)?.parse::<u64>().ok()? / 1024)
}

/// Free RAM needed before loading a model of `size` bytes, context included.
pub fn needed_mib(size: u64, on_gpu: bool) -> u64 {
    KEEP_MIB + if on_gpu { GPU_SHARE_MIB } else { size / MIB }
}

/// How many of `n` helpers may run at once. One always may.
pub fn helpers_at_once(available_mib: Option<u64>, n: usize) -> usize {
    match available_mib {
        Some(a) => ((a.saturating_sub(KEEP_MIB) / HELPER_MIB) as usize).clamp(1, n.max(1)),
        None => n.max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_in_ram_needs_its_size_and_one_on_the_card_little() {
        assert_eq!(needed_mib(6000 * MIB, true), 2048);
        assert_eq!(needed_mib(6000 * MIB, false), 7024);
        assert_eq!(helpers_at_once(Some(500), 4), 1);
        assert_eq!(helpers_at_once(Some(4500), 4), 2);
        assert_eq!(helpers_at_once(Some(64_000), 4), 4);
        assert_eq!(helpers_at_once(None, 3), 3);
        assert!(available_mib().is_none_or(|m| m > 0));
    }
}
