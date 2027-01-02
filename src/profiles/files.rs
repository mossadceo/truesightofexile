//! Atomic profile and preset writes. Retain the displaced copy on a late conflict.
use crate::settings::{Language, Settings};
use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
    time::SystemTime,
};
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, ReplaceFileW};

pub(super) fn save(
    path: &Path,
    profile: &Settings,
    expected: Option<&[u8]>,
) -> io::Result<Vec<u8>> {
    let conflict = profile.language.text(
        "Файл изменён на диске. Перечитайте настройки через меню в трее.",
        "The profile changed on disk. Reload settings from the tray menu.",
    );
    let mut bytes = serde_json::to_vec_pretty(profile)?;
    bytes.push(b'\n');
    write_checked(path, &bytes, expected, conflict, profile.language)?;
    Ok(bytes)
}

fn write_checked(
    path: &Path,
    bytes: &[u8],
    expected: Option<&[u8]>,
    conflict: &str,
    lang: Language,
) -> io::Result<()> {
    use std::{fs::OpenOptions, io::Write};
    let check_source = || {
        if Settings::profile_source(path)?.as_deref() != expected {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, conflict));
        }
        Ok(())
    };
    check_source()?;
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = path.with_extension(format!("{}-{time}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        check_source()?;
        replace_checked(path, &temp, expected, lang)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

pub(super) fn replace_checked(
    path: &Path,
    temp: &Path,
    expected: Option<&[u8]>,
    lang: Language,
) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    let path = parent.join(
        path.file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?,
    );
    let temp = parent.join(
        temp.file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?,
    );
    let path_wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let temp_wide: Vec<_> = temp.as_os_str().encode_wide().chain([0]).collect();
    let Some(expected) = expected else {
        return if unsafe { MoveFileExW(temp_wide.as_ptr(), path_wide.as_ptr(), 0) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        };
    };
    // Keep the displaced bytes if another editor writes after the final check.
    let backup = temp.with_extension("backup.json");
    let backup_wide: Vec<_> = backup.as_os_str().encode_wide().chain([0]).collect();
    if unsafe {
        ReplaceFileW(
            path_wide.as_ptr(),
            temp_wide.as_ptr(),
            backup_wide.as_ptr(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        return Err(io::Error::other(format!("{error} ({})", backup.display())));
    }
    if std::fs::read(&backup).is_ok_and(|displaced| displaced == expected) {
        let _ = std::fs::remove_file(backup);
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "{} {}",
                lang.text(
                    "Внешние изменения сохранены в копии:",
                    "External changes were preserved in:"
                ),
                backup.display()
            ),
        ))
    }
}

pub(crate) fn hiveblood_path(profile: &Path) -> PathBuf {
    profile.with_extension("hiveblood.json")
}

pub(crate) fn save_hiveblood(
    path: &Path,
    balances: &std::collections::BTreeMap<String, u32>,
) -> io::Result<()> {
    let expected = Settings::profile_source(path)?;
    write_checked(
        path,
        &serde_json::to_vec(balances)?,
        expected.as_deref(),
        "Hiveblood cache changed on disk",
        Language::En,
    )
}

pub(crate) fn export_preset(
    path: &Path,
    profile: &Path,
    bytes: &[u8],
    lang: Language,
) -> io::Result<()> {
    let journal = profile.with_extension("hideouts.json");
    let hiveblood = hiveblood_path(profile);
    for profile in [profile, journal.as_path(), hiveblood.as_path()] {
        let same_name =
            path.file_name()
                .zip(profile.file_name())
                .is_some_and(|(name, profile_name)| {
                    name.to_string_lossy().to_lowercase()
                        == profile_name.to_string_lossy().to_lowercase()
                });
        let same_directory =
            path.parent()
                .zip(profile.parent())
                .is_some_and(|(parent, profile_parent)| {
                    parent.canonicalize().ok().is_some_and(|parent| {
                        profile_parent
                            .canonicalize()
                            .is_ok_and(|profile_parent| parent == profile_parent)
                    })
                });
        if path == profile
            || same_name && same_directory
            || path
                .canonicalize()
                .ok()
                .is_some_and(|path| profile.canonicalize().is_ok_and(|profile| profile == path))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                lang.text(
                    "Выберите другой файл. Этот файл используется радаром.",
                    "Choose another file. Radar uses this file.",
                ),
            ));
        }
    }
    let expected = Settings::profile_source(path)?;
    write_checked(
        path,
        bytes,
        expected.as_deref(),
        lang.text(
            "Файл экспорта изменился. Выберите путь снова.",
            "The export file changed. Choose the path again.",
        ),
        lang,
    )
}

pub(super) fn recovery_copy(profile: &Settings) -> io::Result<PathBuf> {
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    #[cfg(test)]
    let directory = crate::test_dir();
    #[cfg(not(test))]
    let directory = std::env::temp_dir();
    let path = directory.join(format!(
        "truesightofexile-unsaved-{}-{time}.json",
        std::process::id(),
    ));
    save(&path, profile, None)?;
    Ok(path)
}
