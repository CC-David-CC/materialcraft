use super::*;
use craft_nightly::{ProfileError, validate_and_prepare_root};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = loop {
            let candidate = std::env::temp_dir().join(format!("materialcraft-profile-policy-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&candidate) {
                Ok(()) => break std::fs::canonicalize(candidate).unwrap(),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create owned fixture: {error}"),
            }
        };
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn failed_profile_preparation_does_not_start_with_stable() {
    let tmp = Fixture::new();
    let root = tmp.path().join("not-a-directory");
    std::fs::write(&root, b"an ordinary file").unwrap();
    let argv = craft_nightly::launch_arguments(&root, &[]);
    let result = crate::launch_profile::prepare_launch(craft_nightly::BuildFlavor::NightlyV1, argv);
    assert!(matches!(result, Err(ProfileError::NotADirectory(_))));
    assert_eq!(std::fs::read(&root).unwrap(), b"an ordinary file");
}

#[test]
fn materialcraft_profile_spec_preserves_fencing_configuration() {
    let spec = spec();
    assert_eq!(spec.app_id, "materialcraft");
    assert_eq!(spec.display_name, "MaterialCraft");
    assert_eq!(spec.stable_dir_names, &["materialcraft", "MaterialCraft"]);
    assert_eq!(spec.stable_package_id, "ai.storyteller.materialcraft");
    assert_eq!(spec.nightly_package_id, "ai.storyteller.materialcraft.nightly");
    assert_eq!(spec.profile_root_env, None);
    assert_eq!(spec.forbidden_env_vars, &["MATERIALCRAFT_DATA_DIR", "MATERIALCRAFT_CACHE_DIR", "MATERIALCRAFT_NO_PREFS"]);
    assert_eq!(spec.portable_markers, &["portable.txt"]);
    assert_eq!(spec.folder_only_entries, &[RECOVERY, "cache", "cache/previews"]);
}

#[test]
fn extra_forbidden_roots_include_documents_and_platform_boundaries() {
    let fixture = Fixture::new();
    let home = fixture.path().join("home");
    let mut env = BTreeMap::<String, OsString>::new();
    env.insert("HOME".into(), home.clone().into_os_string());
    #[cfg(target_os = "windows")]
    {
        env.insert("USERPROFILE".into(), home.clone().into_os_string());
        env.insert("ProgramFiles".into(), fixture.path().join("ProgramFiles").into_os_string());
    }
    let spec = spec_with_env(&|key| env.get(key).cloned());
    assert!(spec.extra_forbidden_roots.contains(&home.join("Documents").join("MaterialCraft")));
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        assert!(spec.extra_forbidden_roots.contains(&PathBuf::from("/usr/bin/materialcraft")));
        assert!(spec.extra_forbidden_roots.contains(&PathBuf::from("/usr/local/bin/materialcraft")));
        assert!(spec.extra_forbidden_roots.contains(&PathBuf::from("/opt/materialcraft")));
        assert!(spec.extra_forbidden_roots.contains(&home.join(".var/app/ai.storyteller.materialcraft")));
    }
    #[cfg(target_os = "macos")]
    {
        assert!(spec.extra_forbidden_roots.contains(&home.join("Library/Preferences/ai.storyteller.materialcraft.plist")));
        assert!(spec.extra_forbidden_roots.contains(&home.join("Library/Saved Application State/ai.storyteller.materialcraft.savedState")));
        assert!(spec.extra_forbidden_roots.contains(&home.join("Applications/MaterialCraft.app")));
        assert!(spec.extra_forbidden_roots.contains(&PathBuf::from("/Applications/MaterialCraft.app")));
    }
    #[cfg(target_os = "windows")]
    {
        assert!(spec.extra_forbidden_roots.contains(&fixture.path().join("ProgramFiles").join("MaterialCraft")));
    }
}

#[test]
fn nightly_profile_creates_reopens_and_enforces_folder_only_entries() {
    let fixture = Fixture::new();
    let spec = spec();
    let private = fixture.path().join("nightly-reopen");

    assert_eq!(validate_and_prepare_root(&private, &spec).unwrap(), private);
    for name in ["app.ron", "nightly-session.lock", "nightly-session.json"] {
        std::fs::write(private.join(name), b"saved profile data").unwrap();
    }
    for name in [RECOVERY, "cache"] {
        std::fs::create_dir(private.join(name)).unwrap();
    }
    assert_eq!(validate_and_prepare_root(&private, &spec).unwrap(), private);
    assert_eq!(std::fs::read(private.join("app.ron")).unwrap(), b"saved profile data");

    for name in [RECOVERY, "cache"] {
        let path = private.join(name);
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, b"not a directory").unwrap();
        assert!(matches!(validate_and_prepare_root(&private, &spec), Err(ProfileError::ExpectedDirectoryEntry(_))), "{name} must stay a directory");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
    }

    let previews = private.join("cache/previews");
    std::fs::create_dir(&previews).unwrap();
    assert_eq!(validate_and_prepare_root(&private, &spec).unwrap(), private);
    std::fs::remove_dir(&previews).unwrap();
    std::fs::write(&previews, b"not a directory").unwrap();
    assert!(matches!(validate_and_prepare_root(&private, &spec), Err(ProfileError::ExpectedDirectoryEntry(_))));
}

#[test]
fn stable_documents_and_extra_forbidden_roots_are_fenced() {
    let fixture = Fixture::new();
    let documents = fixture.path().join("home/Documents/MaterialCraft");
    std::fs::create_dir_all(documents.join("autosave")).unwrap();
    std::fs::write(documents.join("autosave/1.mcraft"), b"stable autosave bytes").unwrap();

    let mut env = BTreeMap::<String, OsString>::new();
    env.insert("HOME".into(), fixture.path().join("home").into_os_string());
    #[cfg(target_os = "windows")]
    env.insert("USERPROFILE".into(), fixture.path().join("home").into_os_string());
    let spec = spec_with_env(&|key| env.get(key).cloned());

    for candidate in [documents.clone(), documents.join("nightly"), documents.join("autosave/nightly")] {
        let existed = candidate.exists();
        assert!(matches!(validate_and_prepare_root(&candidate, &spec), Err(ProfileError::ForbiddenRootOverlap { .. })));
        assert_eq!(candidate.exists(), existed, "{}", candidate.display());
    }
    assert_eq!(std::fs::read(documents.join("autosave/1.mcraft")).unwrap(), b"stable autosave bytes");
}

#[test]
fn nightly_refuses_stable_windows_install_folders() {
    let fixture = Fixture::new();
    let program_files_64 = fixture.path().join("Program Files 64");
    let program_files_native = fixture.path().join("Program Files Native");
    let program_files_32 = fixture.path().join("Program Files 32");
    let local_app_data = fixture.path().join("Local AppData");
    let env = |key: &str| {
        let path = match key {
            "ProgramW6432" => &program_files_64,
            "ProgramFiles" => &program_files_native,
            "ProgramFiles(x86)" => &program_files_32,
            "LOCALAPPDATA" => &local_app_data,
            _ => return None,
        };

        Some(path.as_os_str().to_owned())
    };
    let spec = spec_with_env(&env);

    // Exercise the same Windows root collection when the test runs on another platform
    #[cfg(not(target_os = "windows"))]
    let spec = {
        let mut spec = spec;
        add_windows_install_roots(&mut spec.extra_forbidden_roots, &env);
        spec
    };

    let machine_bases = [program_files_64, program_files_native, program_files_32];
    let legacy_roots = machine_bases.iter().map(|base| base.join("MaterialCraft"));
    let suite_roots = machine_bases.iter().map(|base| base.join("ArtCraft").join("MaterialCraft"));
    let user_root = local_app_data.join("Programs").join("ArtCraft").join("MaterialCraft");
    let mut admitted_paths = Vec::new();

    for stable_root in legacy_roots.chain(suite_roots).chain([user_root]) {
        let candidate = stable_root.join("nightly");
        let result = validate_and_prepare_root(&candidate, &spec);
        if !matches!(result, Err(ProfileError::ForbiddenRootOverlap { .. })) || candidate.exists() {
            admitted_paths.push((candidate, result));
        }
    }

    assert!(admitted_paths.is_empty(), "stable installation paths must remain fenced: {admitted_paths:?}");
}

#[test]
fn relative_and_parent_traversal_roots_are_refused() {
    let spec = spec();
    assert!(matches!(validate_and_prepare_root(Path::new("relative/nightly"), &spec), Err(ProfileError::RelativeProfileRoot(_))));
    let traversal = if cfg!(windows) { Path::new(r"C:\nightly\..\escape") } else { Path::new("/nightly/../escape") };
    assert!(matches!(validate_and_prepare_root(traversal, &spec), Err(ProfileError::ParentTraversalInProfileRoot(_))));
}

#[cfg(unix)]
#[test]
fn symlink_and_hardlink_entries_inside_profile_are_refused() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let spec = spec();
    let outside = fixture.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let outside_file = outside.join("stable.ron");
    std::fs::write(&outside_file, b"stable bytes").unwrap();

    let with_symlink = fixture.path().join("nightly-symlink");
    std::fs::create_dir(&with_symlink).unwrap();
    symlink(&outside_file, with_symlink.join("app.ron")).unwrap();
    assert!(matches!(validate_and_prepare_root(&with_symlink, &spec), Err(ProfileError::SymlinkEntry(_))));

    let with_hardlink = fixture.path().join("nightly-hardlink");
    std::fs::create_dir(&with_hardlink).unwrap();
    std::fs::hard_link(&outside_file, with_hardlink.join("app.ron")).unwrap();
    assert!(matches!(validate_and_prepare_root(&with_hardlink, &spec), Err(ProfileError::HardlinkedEntry { nlink: 2, .. })));
    assert_eq!(std::fs::read(&outside_file).unwrap(), b"stable bytes");
}
