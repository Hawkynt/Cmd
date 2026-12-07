//! What `FORMAT` reports about a file system it made, read back from the boot sector: FAT12/16/32
//! after Microsoft's *FAT: General Overview of On-Disk Format* (BPB fields, the cluster-count rule
//! for the FAT type), exFAT after Microsoft's *exFAT File System Specification* (main boot sector
//! fields), NTFS from its BPB.

/// The summary lines of a fresh file system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// `FAT12`, `FAT16`, `FAT32`, `exFAT`, `NTFS`.
    pub file_system: String,
    /// Bytes per allocation unit.
    pub cluster: u64,
    /// Allocation units.
    pub clusters: u64,
    /// Bits per FAT entry (FAT only).
    pub fat_bits: Option<u8>,
    pub serial: u32,
}

impl Geometry {
    /// Bytes in all allocation units.
    pub fn total(&self) -> u64 {
        self.cluster * self.clusters
    }

    /// Bytes available right after formatting: FAT32 and exFAT keep their root directory (exFAT
    /// also its bitmap and up-case table) in allocation units.
    pub fn available(&self) -> u64 {
        let used = match self.file_system.as_str() {
            "FAT32" => 1,
            "exFAT" => 3,
            _ => 0,
        };
        self.cluster * self.clusters.saturating_sub(used)
    }

    /// Allocation units free after formatting.
    pub fn free_clusters(&self) -> u64 {
        self.available() / self.cluster.max(1)
    }
}

fn u16_at(b: &[u8], i: usize) -> u64 {
    u16::from_le_bytes([b[i], b[i + 1]]) as u64
}

fn u32_at(b: &[u8], i: usize) -> u64 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as u64
}

fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap_or_default())
}

/// Reads a boot sector; `None` when it is none of the three.
pub fn read(b: &[u8]) -> Option<Geometry> {
    if b.len() < 512 {
        return None;
    }
    if &b[3..11] == b"EXFAT   " {
        let cluster = 1u64 << (b[108] as u32 + b[109] as u32);
        return Some(Geometry {
            file_system: "exFAT".into(),
            cluster,
            clusters: u32_at(b, 92),
            fat_bits: None,
            serial: u32_at(b, 100) as u32,
        });
    }
    if &b[3..11] == b"NTFS    " {
        let cluster = u16_at(b, 11) * b[13] as u64;
        return Some(Geometry {
            file_system: "NTFS".into(),
            cluster,
            clusters: u64_at(b, 40) * u16_at(b, 11) / cluster.max(1),
            fat_bits: None,
            serial: u64_at(b, 72) as u32,
        });
    }
    // FAT: BPB_BytsPerSec 11, BPB_SecPerClus 13, BPB_RsvdSecCnt 14, BPB_NumFATs 16,
    // BPB_RootEntCnt 17, BPB_TotSec16 19, BPB_FATSz16 22, BPB_TotSec32 32, BPB_FATSz32 36.
    let bytes = u16_at(b, 11);
    let per_cluster = b[13] as u64;
    if ![512, 1024, 2048, 4096].contains(&bytes) || per_cluster == 0 || u16_at(b, 510) != 0xAA55 {
        return None;
    }
    let reserved = u16_at(b, 14);
    let fats = b[16] as u64;
    let root_sectors = (u16_at(b, 17) * 32).div_ceil(bytes);
    let total = if u16_at(b, 19) != 0 { u16_at(b, 19) } else { u32_at(b, 32) };
    let fat_size = if u16_at(b, 22) != 0 { u16_at(b, 22) } else { u32_at(b, 36) };
    let data = total.checked_sub(reserved + fats * fat_size + root_sectors)?;
    let clusters = data / per_cluster;
    // The FAT type follows from the cluster count alone (the specification's rule).
    let (bits, serial_at) = if clusters < 4085 {
        (12, 39)
    } else if clusters < 65525 {
        (16, 39)
    } else {
        (32, 67)
    };
    Some(Geometry {
        file_system: format!("FAT{bits}"),
        cluster: bytes * per_cluster,
        clusters,
        fat_bits: Some(bits),
        serial: u32_at(b, serial_at) as u32,
    })
}

/// The volume serial MS-DOS derived from the date and time of the format: the low word is
/// `hour:minute` plus the year, the high word `month:day` plus `second:hundredth`.
pub fn dos_serial(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8, hundredth: u8) -> u32 {
    let low = (u16::from(hour) << 8 | u16::from(minute)).wrapping_add(year);
    let high = (u16::from(month) << 8 | u16::from(day)).wrapping_add(u16::from(second) << 8 | u16::from(hundredth));
    (u32::from(high) << 16) | u32::from(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The boot sector `mkfs.fat` writes for a 1.44 MB floppy: 512-byte sectors, one per cluster,
    /// one reserved, two FATs of nine sectors, 224 root entries, 2880 sectors.
    fn floppy() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[3..11].copy_from_slice(b"mkfs.fat");
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 1;
        b[14..16].copy_from_slice(&1u16.to_le_bytes());
        b[16] = 2;
        b[17..19].copy_from_slice(&224u16.to_le_bytes());
        b[19..21].copy_from_slice(&2880u16.to_le_bytes());
        b[22..24].copy_from_slice(&9u16.to_le_bytes());
        b[39..43].copy_from_slice(&0x1A2B_3C4Du32.to_le_bytes());
        b[510] = 0x55;
        b[511] = 0xAA;
        b
    }

    #[test]
    fn a_floppy_reads_as_ms_dos_reported_it() {
        let g = read(&floppy()).unwrap();
        assert_eq!(g.file_system, "FAT12");
        assert_eq!(g.cluster, 512);
        assert_eq!(g.clusters, 2847);
        assert_eq!(g.total(), 1_457_664);
        assert_eq!(g.available(), 1_457_664);
        assert_eq!(g.fat_bits, Some(12));
        assert_eq!(g.serial, 0x1A2B_3C4D);
        assert_eq!(read(&[0u8; 512]), None);
    }

    #[test]
    fn the_serial_comes_from_the_clock_as_in_ms_dos() {
        // 1994-05-31 14:15:16.17: low 0x0E0F + 1994 = 0x15D9, high 0x051F + 0x1011 = 0x1530.
        assert_eq!(dos_serial(1994, 5, 31, 14, 15, 16, 17), 0x1530_15D9);
    }
}
