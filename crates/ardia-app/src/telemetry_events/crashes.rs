use std::ffi::OsString;
use std::path::PathBuf;

use ardia_platform::OsKind;
use ardia_telemetry::native_crash::{self, dump_folder};
use serde_json::{Map, Value, json};

use super::running_image_uuid;

pub fn crash_owner() -> ardia_telemetry::native_crash::Owner {
    let executable = std::env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let bundle = executable
        .find(".app/Contents/")
        .map(|at| executable[..at + ".app".len()].to_owned())
        .unwrap_or_default();
    let info = std::fs::read(format!("{bundle}/Contents/Info.plist")).unwrap_or_default();
    let plist = String::from_utf8_lossy(&info);
    let helpers_dir = format!(
        "{bundle}/Contents/Frameworks/Chromium Framework.framework/Versions/Current/Helpers"
    );
    let helpers = std::fs::read_dir(&helpers_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".app")?.to_owned();
            let plist = std::fs::read(entry.path().join("Contents/Info.plist")).unwrap_or_default();
            Some((
                stem,
                plist_string(&String::from_utf8_lossy(&plist), "CFBundleIdentifier"),
            ))
        })
        .collect();
    ardia_telemetry::native_crash::Owner {
        executable,
        bundle,
        bundle_id: plist_string(&plist, "CFBundleIdentifier").unwrap_or_default(),
        version: plist_string(&plist, "CFBundleShortVersionString"),
        executable_uuid: running_image_uuid(),
        helpers,
    }
}

pub fn plist_string(plist: &str, key: &str) -> Option<String> {
    let at = plist.find(&format!("<key>{key}</key>"))?;
    let rest = &plist[at..];
    let open = rest.find("<string>")? + "<string>".len();
    let close = rest[open..].find("</string>")?;
    Some(rest[open..open + close].trim().to_owned()).filter(|s| !s.is_empty())
}

fn this_launch() -> Option<dump_folder::Launch> {
    let coordinator = super::coordinator()?;
    let config = coordinator.config();
    let data_dir = config.data_dir.clone()?;
    let scratch = config.scratch || config.data_dir_from_env;
    Some(dump_folder::Launch {
        scratch,
        dump_location: std::env::var("BREAKPAD_DUMP_LOCATION").ok(),
        user_data_dir: named_profile(std::env::args_os()),
        ardia_config_home: std::env::var("ARDIA_CONFIG_HOME").ok(),
        xdg_config_home: std::env::var("XDG_CONFIG_HOME").ok(),
        home: std::env::var("HOME").ok(),
        working_dir: std::env::current_dir().ok()?,
        profile: data_dir.join(if scratch {
            crate::adopt::ENGINE_DIR
        } else {
            "User Data"
        }),
    })
}

pub fn named_profile(args: impl IntoIterator<Item = OsString>) -> Option<PathBuf> {
    args.into_iter()
        .take_while(|arg| arg != "--")
        .filter_map(|arg| {
            let named = arg.to_str()?.strip_prefix("--user-data-dir=")?.to_owned();
            (!named.is_empty()).then(|| PathBuf::from(named))
        })
        .last()
}

pub fn crash_database(os: OsKind, launch: &dump_folder::Launch) -> Option<PathBuf> {
    match os {
        OsKind::Mac => None,
        OsKind::Linux => dump_folder::linux_database(launch),
        OsKind::Windows => Some(dump_folder::windows_database(launch)),
    }
}

pub fn report_native_crashes() {
    let Some(client) = ardia_telemetry::client() else {
        return;
    };
    let consent = crate::counted::token();
    let os = OsKind::current();
    if !os.is_mac() {
        if let Some(database) = this_launch().and_then(|launch| crash_database(os, &launch)) {
            native_crash::report_new_dumps(&client, &database, consent.as_ref(), &crash_context);
        }
        return;
    }
    let Some(dir) = native_crash::reports_dir() else {
        return;
    };
    let owner = crash_owner();
    if owner.bundle.is_empty() {
        return;
    }
    native_crash::report_new(&client, &owner, &dir, consent.as_ref(), &crash_context);
}

pub fn crash_context(report: &ardia_telemetry::native_crash::Report) -> Map<String, Value> {
    Map::from_iter([(
        crate::webui_pages::CRASH_FIELD.to_owned(),
        json!(crate::webui_pages::crash_pages(report.time.round() as i64)),
    )])
}
