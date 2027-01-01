//! The drives that music can go to.
//!
//! SLKTR has no unsafe code to ask the system with, so it asks a program of the system.
//!
//! Removable drives are always listed. Fixed disks are listed only when the system confirms that
//! they are connected by USB. The drive that holds the operating system and the drive with the
//! user's folder are never listed, and SLKTR refuses to write to the system drive at all.

use crate::exchange::{Drive, drive_at, mounts_in, output};
use std::path::{Path, PathBuf};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(15);

/// What SLKTR says when a drive root is the drive that holds the operating system.
pub(super) const SYSTEM_REFUSAL: &str = "SLKTR will not write to the drive that holds the operating system. Choose a USB drive instead.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileSystem {
    Fat32,
    ExFat,
    Other,
}

impl FileSystem {
    pub(super) fn named(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "fat32" | "fat" | "fat16" | "vfat" | "msdos" => Self::Fat32,
            "exfat" => Self::ExFat,
            _ => Self::Other,
        }
    }

    /// The largest file that fits.
    pub fn largest_file(self) -> u64 {
        match self {
            Self::Fat32 => u32::MAX.into(),
            _ => u64::MAX,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbDrive {
    /// `E:\` or the folder where it is mounted.
    pub root: PathBuf,
    /// The ID that the drive got when it was formatted, as the system gave it at the listing.
    /// Empty when it is not known, for example for a made-up drive. A plan refuses another drive
    /// at the same place.
    pub id: String,
    /// The name that its owner gave it. Can be empty.
    pub label: String,
    /// The system's own name for the format, to show.
    pub format: String,
    pub free: u64,
    pub size: u64,
    /// Some USB hard disks and SSDs say that they are not.
    pub removable: bool,
}

impl UsbDrive {
    pub fn file_system(&self) -> FileSystem {
        FileSystem::named(&self.format)
    }
}

/// One drive that the system named, with what is known about how it is connected.
pub(super) struct Found {
    pub drive: UsbDrive,
    /// Confirmed to be on USB, or external (macOS). Fixed disks need this.
    pub usb: bool,
    /// The volume's own ID, when the system names one, to leave out the OS volume.
    pub volume: String,
}

/// Asks the drives for their free space, so a sleeping one wakes up. The drive with the system and
/// the one with the user's folder are never in the answer. A fixed disk is only in the answer when
/// the system confirms that it is connected by USB.
pub fn drives() -> Result<Vec<UsbDrive>, String> {
    let home = std::env::home_dir().unwrap_or_default();
    let failed = || "Could not ask the system for its drives.".to_owned();
    let mut found = if cfg!(windows) {
        let system = std::env::var_os("SystemRoot").ok_or_else(failed)?;
        let program = Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let arguments = ["-NoProfile", "-NonInteractive", "-Command", ASK_WINDOWS];
        let answer = output(&program, &arguments, WAIT).ok_or_else(failed)?;
        let found = windows(&String::from_utf8_lossy(&answer)).ok_or_else(failed)?;
        let system = system.to_string_lossy();
        windows_keep(found, &system, &home.to_string_lossy())
    } else if cfg!(target_os = "macos") {
        let mounts = output(Path::new("/sbin/mount"), &[], WAIT).ok_or_else(failed)?;
        let mounts = String::from_utf8_lossy(&mounts).into_owned();
        let system = output(
            Path::new("/usr/sbin/diskutil"),
            &["info", "-plist", "/"],
            WAIT,
        )
        .and_then(|answer| String::from_utf8(answer).ok())
        .and_then(|plist| mac_volume_id(&plist))
        .unwrap_or_default();
        let roots = mounts.lines().filter_map(|line| {
            let (rest, _) = line.rsplit_once(" (")?;
            let (_, root) = rest.split_once(" on ")?;
            root.starts_with("/Volumes/").then(|| PathBuf::from(root))
        });
        let found = roots
            .filter_map(|root| {
                let arguments = ["info", "-plist", root.to_str()?];
                let answer = output(Path::new("/usr/sbin/diskutil"), &arguments, WAIT)?;
                mac(root, std::str::from_utf8(&answer).ok()?)
            })
            .collect();
        mac_keep(found, &system, &home)
    } else {
        let mounts = std::fs::read_to_string("/proc/self/mounts").map_err(|_| failed())?;
        linux(&mounts, &home)
    };
    // The drive keeps its ID in the list, so a plan can tell when another drive took its place.
    for drive in &mut found {
        drive.id = identity(&drive.root).unwrap_or_default();
    }
    found.sort_by(|a, b| (!a.removable, &a.root).cmp(&(!b.removable, &b.root)));
    Ok(found)
}

/// The ID that a drive got when it was formatted.
pub(super) fn identity(root: &Path) -> Option<String> {
    match drive_at(root) {
        Drive::Known(volume) => Some(volume.id),
        _ => None,
    }
}

/// Where the operating system is installed.
pub(super) fn system_folder() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("SystemDrive"))
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    } else {
        Some(PathBuf::from("/"))
    }
}

/// Refuses a drive root that is the drive holding the operating system.
pub(super) fn refuse_system(root: &Path) -> Result<(), String> {
    let system = system_folder().ok_or_else(|| {
        "SLKTR cannot tell which drive holds the operating system, so it will not write to this \
         drive."
            .to_owned()
    })?;
    if is_system_drive(root, &system) {
        return Err(SYSTEM_REFUSAL.to_owned());
    }
    if cfg!(target_os = "macos") {
        // Another mount of the volume that holds the operating system.
        let same = output(Path::new("/sbin/mount"), &[], WAIT)
            .is_some_and(|mounts| mount_same_device(&String::from_utf8_lossy(&mounts), root));
        if same {
            return Err(SYSTEM_REFUSAL.to_owned());
        }
    } else if !cfg!(windows) {
        // A bind mount of the root file system at another folder.
        let same = std::fs::read_to_string("/proc/self/mounts")
            .is_ok_and(|mounts| linux_same_device(&mounts, root));
        if same {
            return Err(SYSTEM_REFUSAL.to_owned());
        }
    }
    Ok(())
}

/// Whether `root` is a mount of the same device as `/`, in `/proc/self/mounts` form.
pub(super) fn linux_same_device(mounts: &str, root: &Path) -> bool {
    let normalize = |folder: &str| folder.trim_end_matches('/').to_owned();
    let wanted = normalize(&root.to_string_lossy());
    if wanted.is_empty() {
        return true;
    }
    let system = mounts_in(mounts)
        .find(|(_, folder, _)| folder == "/")
        .map(|(device, _, _)| device.to_owned());
    let Some(system) = system else {
        return false;
    };
    mounts_in(mounts).any(|(device, folder, _)| normalize(&folder) == wanted && device == system)
}

/// The device of the mount at `root` in `mount` output, such as `/dev/disk3s1 on / (apfs, local)`.
pub(super) fn mount_device(mounts: &str, root: &str) -> Option<String> {
    let wanted = root.trim_end_matches('/');
    mounts.lines().find_map(|line| {
        let (rest, _) = line.rsplit_once(" (")?;
        let (device, folder) = rest.split_once(" on ")?;
        (folder.trim_end_matches('/') == wanted).then(|| device.to_owned())
    })
}

/// Whether `root` is another mount of the volume that `/` is on, in `mount` output form.
pub(super) fn mount_same_device(mounts: &str, root: &Path) -> bool {
    let Some(system) = mount_device(mounts, "/") else {
        return false;
    };
    let root = root.to_string_lossy();
    mount_device(mounts, &root).is_some_and(|device| device == system)
}

/// Whether `root` is the root of the drive that holds the operating system that `system` is on.
/// `/` is the root file system, and on Windows the root of the current drive, so it never counts
/// as a drive for exports. Works on the text of a path on every system, for tests.
pub(super) fn is_system_drive(root: &Path, system: &Path) -> bool {
    let root = root.to_string_lossy();
    let system = system.to_string_lossy();
    if root == "/" {
        return true;
    }
    if let Some(letter) = windows_root(&root) {
        return drive_letter(&system) == Some(letter);
    }
    inside(&root, &system)
}

/// The letter of a Windows drive root such as `C:\` or `D:`, in small letters.
fn windows_root(text: &str) -> Option<u8> {
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    let bytes = text.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    if bytes[2..].iter().all(|b| *b == b'\\' || *b == b'/') {
        Some(bytes[0].to_ascii_lowercase())
    } else {
        None
    }
}

/// The drive letter of any Windows path, in small letters.
fn drive_letter(text: &str) -> Option<u8> {
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    let bytes = text.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| bytes[0].to_ascii_lowercase())
}

/// Whether `path` is `root` or inside it, with either slash and without capital letters.
fn inside(root: &str, path: &str) -> bool {
    let norm = |text: &str| {
        text.replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let (root, path) = (norm(root), norm(path));
    !root.is_empty()
        && (path == root
            || path
                .strip_prefix(&root)
                .is_some_and(|rest| rest.starts_with('\\')))
}

pub(super) const ASK_WINDOWS: &str = "[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
$usb = @{}
try {
    foreach ($disk in Get-Disk -ErrorAction Stop) {
        try {
            if ([string]$disk.BusType -ne 'USB') { continue }
            foreach ($part in Get-Partition -DiskNumber $disk.Number -ErrorAction SilentlyContinue) {
                if ($part.DriveLetter -and [int]$part.DriveLetter -gt 0) {
                    $usb[([string][char]$part.DriveLetter + ':').ToUpper()] = $true
                }
            }
        } catch { }
    }
} catch { }
try {
    foreach ($disk in Get-CimInstance Win32_DiskDrive -ErrorAction Stop) {
        $isUsb = $false
        try {
            $isUsb = ([string]$disk.InterfaceType -eq 'USB') -or
                ([string]$disk.PNPDeviceID -like 'USBSTOR*') -or
                ([string]$disk.PNPDeviceID -like 'USB\\*')
        } catch { }
        if (-not $isUsb) { continue }
        try {
            $parts = Get-CimAssociatedInstance -InputObject $disk -ResultClassName Win32_DiskPartition -ErrorAction Stop
            foreach ($part in $parts) {
                $logical = Get-CimAssociatedInstance -InputObject $part -ResultClassName Win32_LogicalDisk -ErrorAction Stop
                foreach ($disk2 in $logical) {
                    if ($disk2.DeviceID) { $usb[([string]$disk2.DeviceID).ToUpper()] = $true }
                }
            }
        } catch { }
    }
} catch { }
foreach ($drive in [IO.DriveInfo]::GetDrives()) {
    $kind = [int]$drive.DriveType
    if ($kind -ne 2 -and $kind -ne 3) { continue }
    try {
        if (-not $drive.IsReady) { continue }
        $root = $drive.Name
        $key = $root.TrimEnd('\\').ToUpper()
        $onUsb = 0
        if ($usb.ContainsKey($key)) { $onUsb = 1 }
        ($kind, $onUsb, $root, $drive.DriveFormat, $drive.AvailableFreeSpace, $drive.TotalSize,
            $drive.VolumeLabel) -join '|'
    } catch { }
}
'end'";

/// Lines such as `2|0|E:\|exFAT|1000|2000|DJ STICK`, where the second number says that the disk is
/// on USB. `None` when the answer is cut off.
pub(super) fn windows(answer: &str) -> Option<Vec<Found>> {
    let mut drives = Vec::new();
    for line in answer.lines().map(str::trim_end) {
        if line == "end" {
            return Some(drives);
        }
        let parts: Vec<&str> = line.splitn(7, '|').collect();
        let [kind, usb, root, format, free, size, label] = parts[..] else {
            continue;
        };
        let (Ok(free), Ok(size)) = (free.parse(), size.parse()) else {
            continue;
        };
        drives.push(Found {
            drive: UsbDrive {
                root: root.into(),
                id: String::new(),
                label: label.to_owned(),
                format: format.to_owned(),
                free,
                size,
                removable: kind == "2",
            },
            usb: usb == "1",
            volume: String::new(),
        });
    }
    None
}

/// The Windows drives that may be exported to: removable ones, and fixed ones that are on USB.
/// The drive with `system_root` and the drive with `home` are left out.
pub(super) fn windows_keep(found: Vec<Found>, system_root: &str, home: &str) -> Vec<UsbDrive> {
    found
        .into_iter()
        .filter(|entry| entry.drive.removable || entry.usb)
        .map(|entry| entry.drive)
        .filter(|drive| !is_system_drive(&drive.root, Path::new(system_root)))
        .filter(|drive| !inside(&drive.root.to_string_lossy(), home))
        .collect()
}

/// Reads the answer of `diskutil info -plist`. Returns `None` when the answer is not for `root`.
pub(super) fn mac(root: PathBuf, plist: &str) -> Option<Found> {
    let value = |key: &str| {
        let (_, rest) = plist.split_once(&format!("<key>{key}</key>"))?;
        Some(rest.trim_start())
    };
    let text = |key: &str, kind: &str| {
        let inside = value(key)?.strip_prefix(&format!("<{kind}>"))?;
        inside.split_once('<').map(|(text, _)| text.to_owned())
    };
    let yes = |key: &str| value(key).is_some_and(|value| value.starts_with("<true/>"));
    if text("MountPoint", "string")? != root.to_string_lossy() {
        return None;
    }
    let number = |key: &str| text(key, "integer")?.parse::<u64>().ok();
    let removable = yes("RemovableMediaOrExternalDevice") || yes("RemovableMedia");
    let bus = text("BusProtocol", "string").is_some_and(|bus| bus.eq_ignore_ascii_case("USB"));
    let external = removable
        || value("Internal").is_some_and(|value| value.starts_with("<false/>"))
        || text("DeviceLocation", "string").is_some_and(|at| at.eq_ignore_ascii_case("External"));
    Some(Found {
        drive: UsbDrive {
            id: String::new(),
            label: text("VolumeName", "string").unwrap_or_default(),
            format: match text("FilesystemType", "string")?.as_str() {
                "msdos" => "FAT32".into(),
                "exfat" => "exFAT".into(),
                other => other.to_uppercase(),
            },
            free: number("APFSContainerFree")
                .filter(|free| *free > 0)
                .or_else(|| number("FreeSpace"))?,
            size: number("TotalSize").or_else(|| number("VolumeSize"))?,
            removable,
            root,
        },
        usb: bus || external,
        volume: text("VolumeUUID", "string").unwrap_or_default(),
    })
}

/// The volume ID of the operating system's own volume in `diskutil info -plist /`.
pub(super) fn mac_volume_id(plist: &str) -> Option<String> {
    let (_, rest) = plist.split_once("<key>VolumeUUID</key>")?;
    let inside = rest.trim_start().strip_prefix("<string>")?;
    inside
        .split_once("</string>")
        .map(|(text, _)| text.to_owned())
}

/// The macOS drives that may be exported to: removable or external ones, and USB disks. The
/// OS volume and volumes with the user's home folder are left out.
pub(super) fn mac_keep(found: Vec<Found>, system_volume: &str, home: &Path) -> Vec<UsbDrive> {
    found
        .into_iter()
        .filter(|entry| entry.drive.removable || entry.usb)
        .filter(|entry| {
            let same_volume =
                !system_volume.is_empty() && entry.volume.eq_ignore_ascii_case(system_volume);
            !same_volume && !is_system_drive(&entry.drive.root, Path::new("/"))
        })
        .map(|entry| entry.drive)
        .filter(|drive| home.as_os_str().is_empty() || !home.starts_with(&drive.root))
        .collect()
}

fn linux(mounts: &str, home: &Path) -> Vec<UsbDrive> {
    linux_from(mounts, home, |device, folder| {
        let (free, size) = output(Path::new("/bin/df"), &["-Pk", folder], WAIT)
            .and_then(|answer| space(&String::from_utf8_lossy(&answer)))?;
        let (removable, usb) = connection(device);
        Some((free, size, removable, usb))
    })
}

/// The Linux drives that may be exported to. `info` gives free bytes, total bytes, whether the
/// device is removable and whether it is on USB; `None` leaves the mount out.
pub(super) fn linux_from(
    mounts: &str,
    home: &Path,
    mut info: impl FnMut(&str, &str) -> Option<(u64, u64, bool, bool)>,
) -> Vec<UsbDrive> {
    let system = mounts_in(mounts)
        .filter(|(_, folder, _)| folder == "/")
        .map(|(device, _, _)| device.to_owned())
        .last();
    let mut drives: Vec<UsbDrive> = Vec::new();
    for (device, folder, format) in mounts_in(mounts) {
        let roots = ["/media/", "/run/media/", "/mnt/"];
        if !device.starts_with("/dev/") || !roots.iter().any(|root| folder.starts_with(root)) {
            continue;
        }
        if system.as_deref() == Some(device)
            || is_system_drive(Path::new(&folder), Path::new("/"))
            || (!home.as_os_str().is_empty() && home.starts_with(&folder))
        {
            continue;
        }
        let Some((free, size, removable, usb)) = info(device, &folder) else {
            continue;
        };
        if !removable && !usb {
            continue;
        }
        drives.retain(|drive| drive.root != Path::new(&folder));
        drives.push(UsbDrive {
            id: String::new(),
            label: Path::new(&folder)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            format: match format {
                "vfat" | "msdos" => "FAT32".into(),
                "exfat" => "exFAT".into(),
                other => other.to_owned(),
            },
            free,
            size,
            removable,
            root: folder.into(),
        });
    }
    drives
}

/// Free and total bytes from `df -Pk`.
pub(super) fn space(answer: &str) -> Option<(u64, u64)> {
    let fields: Vec<&str> = answer.lines().nth(1)?.split_whitespace().collect();
    let bytes = |at: usize| fields.get(at)?.parse::<u64>().ok()?.checked_mul(1024);
    Some((bytes(3)?, bytes(1)?))
}

/// Whether a block device is removable, and whether it is connected by USB.
fn connection(device: &str) -> (bool, bool) {
    let real = std::fs::canonicalize(device).unwrap_or_else(|_| device.into());
    let Some(name) = real.file_name() else {
        return (false, false);
    };
    let Ok(place) = std::fs::canonicalize(Path::new("/sys/class/block").join(name)) else {
        return (false, false);
    };
    let usb = place.to_string_lossy().contains("/usb");
    let removable = place
        .ancestors()
        .take(2)
        .any(|at| std::fs::read_to_string(at.join("removable")).is_ok_and(|v| v.trim() == "1"));
    (removable, usb)
}
