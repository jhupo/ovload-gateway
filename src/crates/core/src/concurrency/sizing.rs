//! Startup defaults for I/O-bound work. The operator can still supply an explicit limit.

use std::num::NonZeroU32;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
struct Capacity {
    cpu: u32,
    memory_mib: u32,
}

impl Capacity {
    fn detect() -> Self {
        let cpu = std::thread::available_parallelism()
            .ok()
            .and_then(|n| u32::try_from(n.get()).ok())
            .unwrap_or(1);
        let host_bytes = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|raw| {
                raw.lines().find_map(|line| {
                    line.strip_prefix("MemTotal:")?
                        .split_whitespace()
                        .next()?
                        .parse::<u64>()
                        .ok()?
                        .checked_mul(1024)
                })
            });
        let mut limit = host_bytes;
        let groups = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        for line in groups.lines() {
            let mut fields = line.splitn(3, ':');
            let (_, Some(controllers), Some(path)) = (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let (root, file) = if controllers.is_empty() {
                ("/sys/fs/cgroup", "memory.max")
            } else if controllers.split(',').any(|c| c == "memory") {
                ("/sys/fs/cgroup/memory", "memory.limit_in_bytes")
            } else {
                continue;
            };
            let root = std::path::Path::new(root);
            let directory = root.join(path.trim_start_matches('/'));
            for ancestor in directory.ancestors().take_while(|p| p.starts_with(root)) {
                if let Some(bytes) = std::fs::read_to_string(ancestor.join(file))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                {
                    limit = Some(limit.map_or(bytes, |current| current.min(bytes)));
                }
            }
        }
        Self {
            cpu,
            memory_mib: limit.map_or(1024, |bytes| u32::try_from(bytes >> 20).unwrap_or(u32::MAX)),
        }
    }

    fn database(self) -> u32 {
        self.cpu
            .saturating_mul(8)
            .min(self.memory_mib / 64)
            .clamp(2, 256)
    }

    fn refresh(self) -> u32 {
        self.cpu
            .saturating_mul(2)
            .min(self.memory_mib / 128)
            .clamp(1, 64)
    }
}

fn available() -> Capacity {
    static CAPACITY: OnceLock<Capacity> = OnceLock::new();
    *CAPACITY.get_or_init(Capacity::detect)
}

#[must_use]
pub fn database_pool_target() -> u32 {
    available().database()
}

#[must_use]
pub fn refresh_concurrency(configured: u32) -> NonZeroU32 {
    NonZeroU32::new(configured)
        .unwrap_or_else(|| NonZeroU32::new(available().refresh()).unwrap_or(NonZeroU32::MIN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrency_sizing_respects_cpu_memory_and_bounds() {
        for (cpu, memory_mib, database, refresh) in [
            (24, 32 * 1024, 192, 48),
            (24, 256, 4, 2),
            (1, 1024, 8, 2),
            (256, 128 * 1024, 256, 64),
            (1, 32, 2, 1),
        ] {
            let host = Capacity { cpu, memory_mib };
            assert_eq!((host.database(), host.refresh()), (database, refresh));
        }
        assert_eq!(refresh_concurrency(3).get(), 3);
        assert!(refresh_concurrency(0).get() <= 64);
    }
}
