//! Metadata-only decisions shared by both scanners. Never open file contents
//! to determine whether a provider needs to fetch the file.
use std::fs::Metadata;

/// Darwin sys/stat.h. Also used by the getattrlistbulk reader.
#[cfg(any(target_os = "macos", test))]
pub fn is_dataless(flags: u32) -> bool {
    const SF_DATALESS: u32 = 0x4000_0000;
    flags & SF_DATALESS != 0
}

#[cfg(any(windows, test))]
fn needs_recall(attributes: u32) -> bool {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const REPARSE_POINT: u32 = 0x400;
    // RECALL_ON_OPEN shares its value with FILE_ATTRIBUTE_EA.
    attributes & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0
        || (attributes & REPARSE_POINT != 0 && attributes & RECALL_ON_OPEN != 0)
}

#[inline]
pub fn is_placeholder(meta: &Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        is_dataless(meta.st_flags())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        needs_recall(meta.file_attributes())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = meta;
        false
    }
}

#[test]
fn placeholder_flags_do_not_confuse_local_or_compressed_files() {
    assert!(is_dataless(0x40000000 | 32));
    assert!(!is_dataless(32 | 0x0080_0000));
    for flags in [0x1000, 0x0040_0020, 0x0004_0400] {
        assert!(needs_recall(flags));
    }
    for flags in [0, 0x20, 0x200, 0x400, 0x40000, 0x80000] {
        assert!(!needs_recall(flags));
    }
}
