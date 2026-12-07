//! `MEM` (MS-DOS 6.22): the memory table. Conventional, upper and reserved memory are what a
//! typical MS-DOS 6.22 machine reported; Extended (XMS) is the host's RAM above the first megabyte,
//! up to the 64 MB XMS 2.0 could address.

use super::done;
use crate::host::{Host, MemoryInfo};
use crate::interp::{Flow, Interpreter, Io};

/// Conventional memory: 640K, of which the resident part of the shell uses this much.
const CONVENTIONAL_K: u64 = 640;
const RESIDENT_K: u64 = 21;
const RESERVED_K: u64 = 384;
const XMS_MAX_K: u64 = 65_535;

use crate::builtins::grouped;

fn row(name: &str, total: u64, used: u64, free: u64) -> String {
    let k = |n: u64| format!("{}K", grouped(n));
    format!("{name:<16}{:>9}{:>10}{:>10}", k(total), k(used), k(free))
}

/// The lines `MEM` prints for a host with this much memory.
pub fn report(memory: Option<MemoryInfo>) -> Vec<String> {
    let m = memory.unwrap_or_default();
    // XMS 2.0 (MS-DOS 6.22's HIMEM.SYS) counts kilobytes in 16 bits: 65,535K at most.
    let xms_total = m.total_kib.saturating_sub(1024).min(XMS_MAX_K);
    let xms_free = m.available_kib.min(xms_total);
    let xms_used = xms_total - xms_free;
    let free_conv = CONVENTIONAL_K - RESIDENT_K;
    let rule = "----------------  -------   -------   -------";
    vec![
        String::new(),
        "Memory Type        Total  =   Used  +   Free".into(),
        rule.into(),
        row("Conventional", CONVENTIONAL_K, RESIDENT_K, free_conv),
        row("Upper", 0, 0, 0),
        row("Reserved", RESERVED_K, RESERVED_K, 0),
        row("Extended (XMS)", xms_total, xms_used, xms_free),
        rule.into(),
        row(
            "Total memory",
            CONVENTIONAL_K + RESERVED_K + xms_total,
            RESIDENT_K + RESERVED_K + xms_used,
            free_conv + xms_free,
        ),
        String::new(),
        row("Total under 1 MB", CONVENTIONAL_K, RESIDENT_K, free_conv),
        String::new(),
        format!(
            "Largest executable program size{:>11}{:>18}",
            format!("{free_conv}K"),
            format!("({} bytes)", grouped(free_conv * 1024))
        ),
        format!("Largest free upper memory block{:>11}{:>18}", "0K", "(0 bytes)"),
        "MS-DOS is resident in the high memory area.".into(),
    ]
}

pub fn mem<H: Host>(me: &mut Interpreter<H>, _rest: &str, io: &Io) -> Flow {
    for line in report(me.host.memory()) {
        me.outln(io, &line);
    }
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_lines_up_as_in_ms_dos() {
        let lines = report(Some(MemoryInfo { total_kib: 16384, available_kib: 14272 }));
        assert_eq!(lines[3], "Conventional         640K       21K      619K");
        assert_eq!(lines[6], "Extended (XMS)    15,360K    1,088K   14,272K");
        assert_eq!(lines[8], "Total memory      16,384K    1,493K   14,891K");
        assert_eq!(lines[12], "Largest executable program size       619K   (633,856 bytes)");
        assert_eq!(lines[13], "Largest free upper memory block         0K         (0 bytes)");
        let big = report(Some(MemoryInfo { total_kib: 32 << 20, available_kib: 30 << 20 }));
        assert_eq!(big[6], "Extended (XMS)    65,535K        0K   65,535K");
    }
}
