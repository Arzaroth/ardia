use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub scratch: bool,
    pub dump_location: Option<String>,
    pub user_data_dir: Option<PathBuf>,
    pub ardia_config_home: Option<String>,
    pub xdg_config_home: Option<String>,
    pub home: Option<String>,
    pub working_dir: PathBuf,
    pub profile: PathBuf,
}

fn filled(value: Option<&String>) -> Option<&Path> {
    value.filter(|value| !value.is_empty()).map(Path::new)
}

pub fn linux_database(launch: &Launch) -> Option<PathBuf> {
    if let Some(chosen) = filled(launch.dump_location.as_ref()) {
        return Some(launch.working_dir.join(chosen));
    }
    let reports = |config: &Path| config.join("ardia").join("Crash Reports");
    if let Some(config) = &launch.ardia_config_home {
        let config = (!config.is_empty()).then(|| launch.working_dir.join(config))?;
        let own = launch
            .user_data_dir
            .as_ref()
            .is_none_or(|named| *named == config.join("ardia"));
        return own.then(|| reports(&config));
    }
    let config = match filled(launch.xdg_config_home.as_ref()) {
        Some(config) => config.to_path_buf(),
        None => filled(launch.home.as_ref())?.join(".config"),
    };
    let everyday = !launch.scratch
        && launch
            .user_data_dir
            .as_ref()
            .is_none_or(|named| *named == config.join("ardia"));
    (everyday && config.is_absolute()).then(|| reports(&config))
}

pub fn windows_database(launch: &Launch) -> PathBuf {
    match filled(launch.dump_location.as_ref()) {
        Some(chosen) => launch.working_dir.join(chosen),
        None => launch
            .user_data_dir
            .as_ref()
            .unwrap_or(&launch.profile)
            .join("Crashpad"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(set: impl FnOnce(&mut Launch)) -> Launch {
        let mut launch = Launch {
            home: Some("/home/me".into()),
            working_dir: "/work".into(),
            profile: "/data/User Data".into(),
            ..Launch::default()
        };
        set(&mut launch);
        launch
    }

    #[test]
    fn linux_reads_the_folder_the_engine_picks_and_never_a_guess() {
        let text = |value: &str| Some(value.to_owned());
        let everyday = "/home/me/.config/ardia/Crash Reports";
        for (what, launch, folder) in [
            ("nothing set", launch(|_| {}), Some(everyday)),
            ("no home", launch(|l| l.home = None), None),
            ("empty home", launch(|l| l.home = text("")), None),
            ("relative home", launch(|l| l.home = text("me")), None),
            (
                "xdg",
                launch(|l| l.xdg_config_home = text("/x")),
                Some("/x/ardia/Crash Reports"),
            ),
            (
                "empty xdg",
                launch(|l| l.xdg_config_home = text("")),
                Some(everyday),
            ),
            (
                "relative xdg",
                launch(|l| l.xdg_config_home = text("x")),
                None,
            ),
            (
                "ardia before xdg",
                launch(|l| {
                    l.ardia_config_home = text("/a");
                    l.xdg_config_home = text("/x");
                }),
                Some("/a/ardia/Crash Reports"),
            ),
            (
                "relative ardia",
                launch(|l| l.ardia_config_home = text("a")),
                Some("/work/a/ardia/Crash Reports"),
            ),
            (
                "empty ardia",
                launch(|l| l.ardia_config_home = text("")),
                None,
            ),
            (
                "location before everything",
                launch(|l| {
                    l.scratch = true;
                    l.dump_location = text("/dumps");
                    l.user_data_dir = Some("/one".into());
                    l.ardia_config_home = text("/a");
                    l.xdg_config_home = text("/x");
                }),
                Some("/dumps"),
            ),
            (
                "relative location",
                launch(|l| l.dump_location = text("dumps")),
                Some("/work/dumps"),
            ),
            (
                "empty location",
                launch(|l| l.dump_location = text("")),
                Some(everyday),
            ),
            (
                "a named profile the launcher did not pass on",
                launch(|l| l.user_data_dir = Some("/one".into())),
                None,
            ),
            (
                "the everyday profile named",
                launch(|l| l.user_data_dir = Some("/home/me/.config/ardia".into())),
                Some(everyday),
            ),
            (
                "another profile with ardia's own config",
                launch(|l| {
                    l.ardia_config_home = text("/a");
                    l.user_data_dir = Some("/one".into());
                }),
                None,
            ),
            ("scratch", launch(|l| l.scratch = true), None),
            (
                "scratch with xdg",
                launch(|l| {
                    l.scratch = true;
                    l.xdg_config_home = text("/x");
                }),
                None,
            ),
            (
                "scratch with its own config",
                launch(|l| {
                    l.scratch = true;
                    l.ardia_config_home = text("/a");
                }),
                Some("/a/ardia/Crash Reports"),
            ),
        ] {
            assert_eq!(linux_database(&launch), folder.map(PathBuf::from), "{what}");
        }
    }

    #[test]
    fn windows_reads_the_chosen_folder_then_the_named_profile_then_its_own() {
        let text = |value: &str| Some(value.to_owned());
        for (what, launch, folder) in [
            ("nothing set", launch(|_| {}), "/data/User Data/Crashpad"),
            (
                "empty location",
                launch(|l| l.dump_location = text("")),
                "/data/User Data/Crashpad",
            ),
            (
                "location",
                launch(|l| l.dump_location = text("/dumps")),
                "/dumps",
            ),
            (
                "relative location",
                launch(|l| l.dump_location = text("dumps")),
                "/work/dumps",
            ),
            (
                "named profile",
                launch(|l| l.user_data_dir = Some("/one".into())),
                "/one/Crashpad",
            ),
            (
                "config homes",
                launch(|l| l.ardia_config_home = text("/a")),
                "/data/User Data/Crashpad",
            ),
        ] {
            assert_eq!(windows_database(&launch), PathBuf::from(folder), "{what}");
        }
    }
}
