//! Made-up computers. No test looks at the folders or drives of this one.

use super::super::detect::*;
use super::super::volume::Drive;
use super::super::*;
use super::import::Lab;
use super::{TempDir, contents, link, slashes};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(30);
const GO: &dyn Fn() -> bool = &|| false;

/// A home folder and two drives inside a temporary folder.
fn computer(system: System) -> (TempDir, Places) {
    let dir = TempDir::new();
    for folder in ["home", "usb", "disk", "nas"] {
        std::fs::create_dir(dir.0.join(folder)).unwrap();
    }
    let home = dir.0.join("home");
    let data = match system {
        System::Windows => "AppData/Local",
        System::Mac => "Library/Application Support",
        System::Linux => ".local/share",
    };
    let places = Places {
        system,
        documents: home.join("Documents"),
        music: home.join("Music"),
        data: home.join(data),
        home,
        drives: vec![dir.0.join("usb"), dir.0.join("disk")],
        network: vec![dir.0.join("nas")],
        drives_known: true,
        ask: |_| Drive::Folder,
    };
    (dir, places)
}

fn found(dir: &TempDir, detection: &Detection) -> Vec<(ExchangeFormat, String, bool)> {
    let root = slashes(&dir.0) + "/";
    detection
        .found
        .iter()
        .map(|found| {
            let path = slashes(&found.path).replace(&root, "");
            (found.format, path, found.on_drive)
        })
        .collect()
}

#[test]
fn every_program_is_found_where_it_keeps_its_library() {
    use ExchangeFormat::*;
    for (system, data) in [
        (System::Windows, "AppData/Local"),
        (System::Mac, "Library/Application Support"),
        (System::Linux, ".local/share"),
    ] {
        let (dir, places) = computer(system);
        let sqlite = format!("home/{data}/Serato/Library/master.sqlite");
        let virtual_dj = format!("home/{data}/VirtualDJ/database.xml");
        let mut expected = vec![
            (Rekordbox, "home/Documents/rekordbox/rekordbox.xml", false),
            (Serato, "home/Music/_Serato_", false),
            (Serato, "usb/_Serato_", true),
            (SeratoSqlite, &sqlite, false),
            (
                Traktor,
                "home/Documents/Native Instruments/Traktor 3.11.1/collection.nml",
                false,
            ),
            (
                Traktor,
                "home/Documents/Native Instruments/Traktor Pro 4/collection.nml",
                false,
            ),
            (EngineDj, "disk/Engine Library/Database2/m.db", true),
            (EngineDj, "home/Music/Engine Library/Database2/m.db", false),
            (VirtualDj, "home/Documents/VirtualDJ/database.xml", false),
            (VirtualDj, &virtual_dj, false),
            (VirtualDj, "usb/VirtualDJ/database.xml", true),
            (AppleMusic, "home/Music/Music/Library.xml", false),
            (AppleMusic, "home/Music/iTunes/iTunes Library.xml", false),
        ];
        let mixxx = match system {
            System::Linux => "home/.mixxx/mixxxdb.sqlite".to_owned(),
            _ => format!("home/{data}/Mixxx/mixxxdb.sqlite"),
        };
        let mixxx_alone = match system {
            System::Windows => None,
            System::Mac => Some(
                "home/Library/Containers/org.mixxx.mixxx/Data/Library/Application Support/Mixxx/\
                 mixxxdb.sqlite",
            ),
            System::Linux => Some("home/.var/app/org.mixxx.Mixxx/.mixxx/mixxxdb.sqlite"),
        };
        expected.push((Mixxx, &mixxx, false));
        expected.extend(mixxx_alone.map(|path| (Mixxx, path, false)));
        expected.push((PioneerUsb, "usb/PIONEER/rekordbox/export.pdb", true));
        expected.push((PioneerUsb, "disk/.PIONEER/rekordbox/export.pdb", true));
        let mac_only = "home/Library/Pioneer/rekordbox/rekordbox.xml";
        dir.write(mac_only, "x");
        if system == System::Mac {
            expected.push((Rekordbox, mac_only, false));
        }
        for (format, path, _) in &expected {
            if *format == Serato {
                dir.write(&format!("{path}/database V2"), "x");
            } else {
                dir.write(path, "x");
            }
        }
        // None of these is a library.
        dir.write("home/Music/iTunes/Library.xml", "");
        dir.write(
            "home/Documents/Native Instruments/Massive/collection.nml",
            "x",
        );
        dir.write("home/Music/rekordbox.xml/folder", "x");
        dir.write("disk/_Serato_/readme.txt", "x");
        dir.write("disk/Backup/_Serato_/database V2", "x");
        dir.write("disk/Music/Engine Library/Database2/m.db", "x");
        dir.write("nas/_Serato_/database V2", "x");

        let before = contents(&dir.0);
        let detection = detect(&places, LONG, GO);
        assert_eq!(contents(&dir.0), before);
        let mut got = found(&dir, &detection);
        let mut expected: Vec<_> = expected
            .into_iter()
            .map(|(format, path, on_drive)| (format, path.to_owned(), on_drive))
            .collect();
        let order: Vec<_> = got.iter().map(|found| found.0).collect();
        assert!(order.is_sorted_by_key(|format| SOURCES.iter().position(|s| s == format)));
        got.sort_by(|a, b| a.1.cmp(&b.1));
        expected.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(got, expected, "{system:?}");
        assert!(detection.unanswered.is_empty() && !detection.drives_unknown);
        assert!(detection.found.iter().all(|f| f.modified_unix_ms.is_some()));
    }
}

const SOURCES: [ExchangeFormat; 10] = ExchangeFormat::SOURCES;

#[test]
fn a_computer_without_any_library_is_not_an_error() {
    let (_dir, mut places) = computer(System::Windows);
    assert_eq!(detect(&places, LONG, GO), Detection::default());
    places.drives.push(places.home.join("gone"));
    places.home = places.home.join("gone");
    assert_eq!(detect(&places, LONG, GO), Detection::default());
}

#[test]
fn the_network_is_never_touched_also_not_through_a_link() {
    let (dir, mut places) = computer(System::Windows);
    dir.write("nas/VirtualDJ/database.xml", "x");
    dir.write("nas/Engine Library/Database2/m.db", "x");
    link(&dir.0.join("nas"), &places.documents);
    link(&dir.0.join("nas"), &dir.0.join("home/Music"));
    link(&dir.0.join("nas/VirtualDJ"), &dir.0.join("usb/VirtualDJ"));
    // A local link is fine, also as the last of several. A circle ends.
    dir.write("disk/real/m.db", "x");
    std::fs::create_dir(dir.0.join("disk/Engine Library")).unwrap();
    link(&dir.0.join("disk/real"), &dir.0.join("disk/middle"));
    link(
        &dir.0.join("disk/middle"),
        &dir.0.join("disk/Engine Library/Database2"),
    );
    link(&dir.0.join("disk/_Serato_"), &dir.0.join("disk/VirtualDJ"));
    link(&dir.0.join("disk/VirtualDJ"), &dir.0.join("disk/_Serato_"));
    let detection = detect(&places, LONG, GO);
    assert_eq!(
        found(&dir, &detection),
        [(
            ExchangeFormat::EngineDj,
            "disk/Engine Library/Database2/m.db".into(),
            true
        )]
    );

    // A home folder on a server. Nobody may ask it, not even whether something is there. A name
    // that no computer has would take seconds.
    places.home = PathBuf::from(r"\\no-such-computer.invalid\dj");
    places.documents = places.home.join("Documents");
    places.music = places.home.join("Music");
    places.data = places.home.join("AppData");
    places.drives = vec![dir.0.join("nas"), PathBuf::from(r"\\no-such.invalid\x")];
    let start = Instant::now();
    assert!(detect(&places, LONG, GO).found.is_empty());
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn without_a_list_of_drives_only_the_home_folder_counts() {
    let (dir, mut places) = computer(System::Windows);
    dir.write("usb/_Serato_/database V2", "x");
    dir.write("home/Music/_Serato_/database V2", "x");
    places.drives_known = false;
    let detection = detect(&places, LONG, GO);
    assert_eq!(found(&dir, &detection).len(), 1);
    assert!(detection.drives_unknown);
    // Elsewhere, a folder in the home folder can be one of a server without showing it.
    for system in [System::Mac, System::Linux] {
        places.system = system;
        assert!(detect(&places, LONG, GO).found.is_empty());
    }
}

#[test]
fn a_drive_that_does_not_answer_holds_nobody_up() {
    let (_dir, places) = computer(System::Linux);
    let slow = |root: &Path, wait: u64| {
        Job::new(root, move || {
            std::thread::sleep(Duration::from_millis(wait));
            wait
        })
    };
    let (usb, disk) = (&places.drives[0], &places.drives[1]);
    let start = Instant::now();
    let limit = Duration::from_millis(200);
    let (answers, unanswered) = run(vec![slow(usb, 1500), slow(disk, 0)], limit, GO);
    assert!(start.elapsed() < Duration::from_millis(1200));
    assert_eq!((answers, unanswered), (vec![0], vec![usb.clone()]));
    // It still waits, so no second thread starts for it.
    let (answers, unanswered) = run(vec![slow(usb, 0), slow(disk, 0)], limit, GO);
    assert_eq!((answers, unanswered), (vec![0], vec![usb.clone()]));
    std::thread::sleep(Duration::from_millis(1500));
    let (answers, unanswered) = run(vec![slow(usb, 0)], LONG, GO);
    assert_eq!((answers, unanswered), (vec![0], vec![]));

    // Two looks at once share a healthy drive, one after the other.
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                let (answers, unanswered) = run(vec![slow(usb, 100)], LONG, GO);
                assert_eq!((answers, unanswered), (vec![100], vec![]));
            });
        }
    });

    let start = Instant::now();
    let (_, unanswered) = run(vec![slow(usb, 1000)], LONG, &|| true);
    assert_eq!(unanswered.len(), 1);
    assert!(start.elapsed() < Duration::from_millis(800));
}

// ── What the systems say ──────────────────────────────────────────────────────────────────

#[test]
fn windows_names_its_folders_and_drives() {
    let answer = "folder|MyDocuments|D:\\Docs\r\nfolder|MyMusic|\\\\server\\dj\\Music\r\n\
                  folder|LocalApplicationData|\r\ndrive|3|C:\\\r\ndrive|2|E:\\\r\n\
                  drive|4|Z:\\\r\ndrive|5|F:\\\r\ndrive|1|G:\\\r\ndrive|0|H:\\\r\nend||\r\n";
    let home = PathBuf::from(r"C:\Users\dj");
    let places = Places::windows(home.clone(), answer);
    let texts = |paths: &[PathBuf]| -> Vec<String> { paths.iter().map(|p| slashes(p)).collect() };
    assert_eq!(slashes(&places.documents), "D:/Docs");
    assert_eq!(slashes(&places.music), "//server/dj/Music");
    assert!(slashes(&places.data).ends_with("AppData/Local"));
    assert_eq!(texts(&places.drives), ["C:/", "E:/"]);
    assert_eq!(texts(&places.network), ["Z:/", "G:/", "H:/"]);
    assert!(places.drives_known);
    assert!(places.is_network(Path::new(r"Z:\Music\_Serato_")));
    // Only Windows takes `z:` and `Z:` for the same drive.
    #[cfg(windows)]
    assert!(places.is_network(Path::new(r"z:\Music\_Serato_")));
    assert!(places.is_network(Path::new(r"\\server\dj\Music")));
    assert!(places.is_network(Path::new("//server/dj")));
    assert!(!places.is_network(Path::new(r"C:\Users\dj")));
    // An answer that was cut off says nothing about the drives.
    for answer in ["", "drive|3|C:\\\r\n"] {
        let places = Places::windows(home.clone(), answer);
        assert!(!places.drives_known);
        #[cfg(windows)]
        assert!(places.is_network(Path::new(r"D:\Docs")));
    }
}

#[test]
fn a_mac_says_which_volumes_are_local() {
    let answer = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\n\
        devfs on /dev (devfs, local, nobrowse)\n\
        /dev/disk4s1 on /Volumes/USB (old) on STICK (exfat, local, nodev, nosuid)\n\
        //dj@nas._smb._tcp.local/music on /Volumes/music (smbfs, nodev, nosuid, mounted by dj)\n\
        map auto_home on /System/Volumes/Data/home (autofs, automounted, nobrowse)\n";
    let places = Places::mac("/Users/dj".into(), Some(answer));
    assert_eq!(
        slashes(&places.data),
        "/Users/dj/Library/Application Support"
    );
    let drives: Vec<String> = places.drives.iter().map(|p| slashes(p)).collect();
    assert_eq!(drives, ["/Volumes/USB (old) on STICK"]);
    assert!(places.is_network(Path::new("/Volumes/music/_Serato_")));
    assert!(!places.is_network(Path::new("/Volumes/music 2")));
    assert!(!places.is_network(Path::new("/Users/dj/Music")));
    assert!(!Places::mac("/Users/dj".into(), None).drives_known);
}

#[test]
fn linux_drives_need_a_file_system_that_is_known_to_be_local() {
    let mounts = "/dev/sda2 / ext4 rw 0 0\nproc /proc proc rw 0 0\n\
        /dev/sdb1 /media/dj/USB\\040STICK exfat rw,nosuid 0 0\n\
        /dev/sdc1 /run/media/dj/DISK fuseblk rw 0 0\n/dev/sdd1 /mnt/data btrfs rw 0 0\n\
        nas:/music /mnt/nas nfs4 rw 0 0\n//nas/x /media/dj/share cifs rw 0 0\n\
        dj@host: /mnt/ssh fuse.sshfs rw 0 0\n/dev/sde1 /srv ext4 rw 0 0\nbroken\n";
    let places = Places::linux("/home/dj".into(), Some(mounts));
    let drives: Vec<String> = places.drives.iter().map(|p| slashes(p)).collect();
    assert_eq!(
        drives,
        ["/media/dj/USB STICK", "/run/media/dj/DISK", "/mnt/data"]
    );
    for path in ["/mnt/nas/a", "/media/dj/share", "/mnt/ssh/x/y"] {
        assert!(places.is_network(Path::new(path)), "{path}");
    }
    assert!(!places.is_network(Path::new("/home/dj/Music")));
    // Older systems list a stand-in for the root first. The last one counts.
    let twice = "rootfs / rootfs rw 0 0\n/dev/sda1 / ext4 rw 0 0\n";
    let places = Places::linux("/home/dj".into(), Some(twice));
    assert!(!places.is_network(Path::new("/home/dj/Music")));
    let on_server = Places::linux("/home/dj".into(), Some("nas:/ /home nfs rw 0 0\n"));
    assert!(on_server.is_network(Path::new("/home/dj/Music")));
    assert!(!Places::linux("/home/dj".into(), None).drives_known);
}

// ── Changed sources ───────────────────────────────────────────────────────────────────────

fn recorded(dir: &TempDir, format: ExchangeFormat, name: &str) -> RecordedSource {
    let path = dir.0.join(name);
    let state = state::measure(format, &path, &|_| true).unwrap();
    RecordedSource {
        format,
        path,
        imported_unix_ms: None,
        mirrored: true,
        volume: None,
        state,
    }
}

#[test]
fn an_import_records_what_a_later_look_compares() {
    let mut lab = Lab::new();
    let song = lab.song("a.mp3");
    let text = format!("#EXTM3U\n{}\n", song.display());
    let path = lab.dir.write("home/set.m3u8", &text);
    lab.merge(&read_source(ExchangeFormat::M3u8, &path, GO).unwrap());
    let sources = recorded_sources(&lab.db).unwrap();
    let [source] = &sources[..] else {
        panic!("{sources:?}")
    };
    assert_eq!((&source.path, source.format), (&path, ExchangeFormat::M3u8));
    assert!(!source.mirrored && source.imported_unix_ms > Some(1_600_000_000_000));

    let (_dir, places) = computer(System::Linux);
    let look = || check_sources(&places, &mut sources.clone(), LONG, GO)[0];
    assert_eq!(look(), SourceStatus::Unchanged);
    lab.dir.write("home/set.m3u8", text + "x.mp3\n");
    assert_eq!(look(), SourceStatus::Updated);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(look(), SourceStatus::NotFound);
    // Reading it is an error too, so nobody can take it for an empty one.
    read_source(ExchangeFormat::M3u8, &path, GO).unwrap_err();
}

#[test]
fn every_file_of_a_source_counts() {
    use ExchangeFormat::*;
    let (dir, places) = computer(System::Windows);
    dir.write("home/m.db", "database");
    dir.write("home/master.sqlite", "database");
    dir.write("home/VirtualDJ/database.xml", "database");
    dir.write("home/VirtualDJ/MyLists/A.subfolders/a.vdjfolder", "list");
    dir.write("home/_Serato_/database V2", "database");
    dir.write("home/_Serato_/Subcrates/a.crate", "crate");
    let check =
        |source: &RecordedSource| check_sources(&places, &mut [source.clone()], LONG, GO)[0];
    for (format, source, part) in [
        (EngineDj, "m.db", "m.db"),
        (EngineDj, "m.db", "m.db-wal"),
        (EngineDj, "m.db", "m.db-journal"),
        (SeratoSqlite, "master.sqlite", "master.sqlite-wal"),
        (
            VirtualDj,
            "VirtualDJ/database.xml",
            "VirtualDJ/database.xml",
        ),
        (
            VirtualDj,
            "VirtualDJ/database.xml",
            "VirtualDJ/MyLists/A.subfolders/a.vdjfolder",
        ),
        (
            VirtualDj,
            "VirtualDJ/database.xml",
            "VirtualDJ/Playlists/new.m3u",
        ),
        (Serato, "_Serato_", "_Serato_/database V2"),
        (Serato, "_Serato_", "_Serato_/Subcrates/a.crate"),
        (Serato, "_Serato_", "_Serato_/Subcrates/new.crate"),
    ] {
        let before = recorded(&dir, format, &format!("home/{source}"));
        assert_eq!(check(&before), SourceStatus::Unchanged, "{part}");
        dir.write(&format!("home/{part}"), "something longer than before");
        assert_eq!(check(&before), SourceStatus::Updated, "{part}");
        let _ = std::fs::write(dir.0.join("home").join(part), "short");
    }
    // An empty WAL is what a clean close leaves, and `-shm` holds no data.
    let _ = std::fs::remove_file(dir.0.join("home/m.db-wal"));
    let before = recorded(&dir, EngineDj, "home/m.db");
    dir.write("home/m.db-wal", "");
    dir.write("home/m.db-shm", "x");
    assert_eq!(check(&before), SourceStatus::Unchanged);
    // A deleted list too, although no file is newer.
    let before = recorded(&dir, VirtualDj, "home/VirtualDJ/database.xml");
    std::fs::remove_file(dir.0.join("home/VirtualDJ/Playlists/new.m3u")).unwrap();
    assert_eq!(check(&before), SourceStatus::Updated);
}

#[test]
fn a_source_on_the_network_is_not_checked() {
    let (dir, places) = computer(System::Windows);
    dir.write("nas/VirtualDJ/database.xml", "x");
    dir.write("nas/crates/a.crate", "x");
    dir.write("usb/_Serato_/database V2", "x");
    let mut sources = vec![
        recorded(
            &dir,
            ExchangeFormat::VirtualDj,
            "nas/VirtualDJ/database.xml",
        ),
        recorded(&dir, ExchangeFormat::Serato, "usb/_Serato_"),
    ];
    // Only a part of the source is elsewhere.
    link(
        &dir.0.join("nas/crates"),
        &dir.0.join("usb/_Serato_/Subcrates"),
    );
    let mut far = sources[0].clone();
    far.path = PathBuf::from(r"\\no-such-computer.invalid\dj\database.xml");
    sources.push(far);
    let mut gone = sources[1].clone();
    gone.path = dir.0.join("usb/unplugged/_Serato_");
    sources.push(gone);
    use SourceStatus::*;
    assert_eq!(
        check_sources(&places, &mut sources, LONG, GO),
        [NotChecked, NotChecked, NotChecked, NotFound]
    );
    let cancelled = check_sources(&places, &mut sources, LONG, &|| true);
    assert_eq!(cancelled, [NotChecked; 4]);
}

#[test]
fn a_list_folder_on_the_network_is_not_opened() {
    let (dir, mut places) = computer(System::Linux);
    dir.write("home/VirtualDJ/database.xml", "x");
    dir.write("home/VirtualDJ/MyLists/Sub/a.vdjfolder", "x");
    let source = recorded(
        &dir,
        ExchangeFormat::VirtualDj,
        "home/VirtualDJ/database.xml",
    );
    for folder in ["MyLists", "MyLists/Sub"] {
        places.network = vec![dir.0.join("home/VirtualDJ").join(folder)];
        let status = check_sources(&places, &mut [source.clone()], LONG, GO);
        assert_eq!(status, [SourceStatus::NotChecked], "{folder}");
    }
}
