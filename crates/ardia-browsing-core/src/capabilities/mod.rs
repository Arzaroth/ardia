mod catalog;
pub mod commands;
pub mod matrix;
pub mod scopes;

pub const CONTRACT_API_VERSION: u32 = 1;

pub use commands::{
    COMMANDS, CommandError, CommandSpec, FieldType, HostModuleId, ParamSpec, authorize_command,
    commands_for_platform, find_command, validate_command_catalog, validate_params,
};
pub use matrix::{
    CapabilitySupport, CompatibilityReport, check_manifest_for_platform, support_for,
};
pub use scopes::{
    BlastRadius, CapabilityKind, ManifestCapabilities, PermissionScope, PluginCapability,
    PluginCapabilitySet, required_capabilities,
};

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::features::Platform;

    use super::*;

    #[test]
    fn capability_keys_round_trip_and_are_unique() {
        assert_eq!(PluginCapability::ALL.len(), 25);
        for (index, &capability) in PluginCapability::ALL.iter().enumerate() {
            assert_eq!(capability as usize, index);
            let key = capability.key();
            assert_ne!(key, "");
            assert_ne!(capability.title(), "");
            assert_eq!(PluginCapability::from_key(key), Some(capability));
            for &other in PluginCapability::ALL.iter().skip(index + 1) {
                assert_ne!(other.key(), key);
            }
        }
        assert_eq!(PluginCapability::from_key("unknownCapability"), None);
    }

    #[test]
    fn capability_set_operations_and_full_access_expansion() {
        let mut set = PluginCapabilitySet::empty();
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
        assert!(set.insert(PluginCapability::Tabs));
        assert!(!set.insert(PluginCapability::Tabs));
        assert!(set.contains(PluginCapability::Tabs));
        assert_eq!(set.len(), 1);
        assert!(set.remove(PluginCapability::Tabs));
        assert!(!set.remove(PluginCapability::Tabs));
        assert!(set.is_empty());

        let always = PluginCapabilitySet::empty().expand_implied();
        assert!(always.contains(PluginCapability::Storage));
        assert!(always.contains(PluginCapability::Theme));
        assert!(!always.contains(PluginCapability::Tabs));

        let full = PluginCapabilitySet::single(PluginCapability::FullAccess).expand_implied();
        assert!(full.contains(PluginCapability::Tabs));
        assert!(full.contains(PluginCapability::Process));
        assert!(full.contains(PluginCapability::Fs));
        assert!(full.contains(PluginCapability::Net));
        assert!(full.contains(PluginCapability::Cdp));
        assert!(full.contains(PluginCapability::Engine));
        assert!(!full.contains(PluginCapability::PrivateWindows));
        assert!(!full.contains(PluginCapability::Extensions));
        assert!(!full.contains(PluginCapability::Programs));
    }

    #[test]
    fn manifest_compatibility_varies_by_platform_and_api_version() {
        let portable = ManifestCapabilities::new(
            PluginCapabilitySet::single(PluginCapability::Tabs)
                .with(PluginCapability::Chrome)
                .with(PluginCapability::Net),
        );
        let desktop_report = check_manifest_for_platform(&portable, Platform::Desktop);
        assert!(desktop_report.is_compatible());
        assert_eq!(desktop_report.adapted.len(), 0);

        for mobile in [Platform::Ios, Platform::Android] {
            let report = check_manifest_for_platform(&portable, mobile);
            assert!(report.is_compatible());
            assert!(
                report
                    .adapted
                    .iter()
                    .any(|(cap, _)| *cap == PluginCapability::Chrome)
            );
            assert_eq!(report.unsupported.len(), 0);
        }

        let desktop_only = ManifestCapabilities::new(
            PluginCapabilitySet::single(PluginCapability::Process)
                .with(PluginCapability::Cdp)
                .with(PluginCapability::Fs),
        );
        assert!(check_manifest_for_platform(&desktop_only, Platform::Desktop).is_compatible());
        for mobile in [Platform::Ios, Platform::Android] {
            let report = check_manifest_for_platform(&desktop_only, mobile);
            assert!(!report.is_compatible());
            assert_eq!(report.unsupported.len(), 3);
        }

        let bad_version = portable.with_api_version(CONTRACT_API_VERSION + 1);
        assert!(!check_manifest_for_platform(&bad_version, Platform::Desktop).is_compatible());
    }

    #[test]
    fn command_catalog_invariants_hold() {
        assert_eq!(validate_command_catalog(), Ok(()));
        assert_eq!(
            commands_for_platform(Platform::Desktop).len(),
            COMMANDS.len()
        );
        let ios_commands = commands_for_platform(Platform::Ios);
        let android_commands = commands_for_platform(Platform::Android);
        assert_eq!(ios_commands.len(), android_commands.len());
        assert_ne!(ios_commands.len(), 0);
        assert!(ios_commands.len() < COMMANDS.len());
        assert!(ios_commands.iter().all(|command| !command.desktop_only));
    }

    #[test]
    fn authorize_command_enforces_platform_and_capabilities() {
        let storage_ok = authorize_command(
            "storage.set",
            PluginCapabilitySet::empty(),
            Platform::Ios,
            &json!({ "key": "k", "value": "v" }),
        );
        assert!(storage_ok.is_ok());

        let missing_cap = authorize_command(
            "tabs.open",
            PluginCapabilitySet::empty(),
            Platform::Android,
            &json!({ "url": "https://example.com" }),
        );
        assert_eq!(
            missing_cap,
            Err(CommandError::MissingCapabilities {
                command: "tabs.open",
                missing: PluginCapabilitySet::single(PluginCapability::Tabs),
            })
        );

        let granted_tabs = PluginCapabilitySet::single(PluginCapability::Tabs);
        let tab_open_ok = authorize_command(
            "tabs.open",
            granted_tabs,
            Platform::Ios,
            &json!({ "url": "https://example.com", "active": true }),
        );
        assert!(tab_open_ok.is_ok());

        let desktop_only_on_mobile =
            authorize_command("tabs.layout", granted_tabs, Platform::Ios, &json!({}));
        assert!(matches!(
            desktop_only_on_mobile,
            Err(CommandError::UnsupportedOnPlatform {
                command: "tabs.layout",
                platform: Platform::Ios,
                ..
            })
        ));

        let cdp_on_mobile = authorize_command(
            "cdp.attach",
            PluginCapabilitySet::single(PluginCapability::Cdp),
            Platform::Android,
            &json!({ "tabId": "t1" }),
        );
        assert!(matches!(
            cdp_on_mobile,
            Err(CommandError::UnsupportedOnPlatform {
                command: "cdp.attach",
                platform: Platform::Android,
                ..
            })
        ));

        let cdp_on_desktop = authorize_command(
            "cdp.attach",
            PluginCapabilitySet::single(PluginCapability::Cdp),
            Platform::Desktop,
            &json!({ "tabId": "t1" }),
        );
        assert!(cdp_on_desktop.is_ok());
    }

    #[test]
    fn authorize_command_validates_params_and_unknown_commands() {
        let granted_tabs = PluginCapabilitySet::single(PluginCapability::Tabs);

        let missing_param =
            authorize_command("tabs.open", granted_tabs, Platform::Desktop, &json!({}));
        assert_eq!(
            missing_param,
            Err(CommandError::MissingParam {
                command: "tabs.open",
                param: "url",
            })
        );

        let wrong_type = authorize_command(
            "tabs.open",
            granted_tabs,
            Platform::Desktop,
            &json!({ "url": 42 }),
        );
        assert_eq!(
            wrong_type,
            Err(CommandError::InvalidParamType {
                command: "tabs.open",
                param: "url",
                expected: FieldType::String,
            })
        );

        let unknown_param = authorize_command(
            "tabs.list",
            granted_tabs,
            Platform::Desktop,
            &json!({ "extra": true }),
        );
        assert_eq!(
            unknown_param,
            Err(CommandError::UnknownParam {
                command: "tabs.list",
                param: "extra".to_owned(),
            })
        );

        let invalid_params_root =
            authorize_command("tabs.list", granted_tabs, Platform::Desktop, &json!([]));
        assert_eq!(
            invalid_params_root,
            Err(CommandError::InvalidParamsType {
                command: "tabs.list",
            })
        );

        let unknown_command = authorize_command(
            "unknown.action",
            PluginCapabilitySet::all(),
            Platform::Desktop,
            &json!({}),
        );
        assert_eq!(
            unknown_command,
            Err(CommandError::UnknownCommand {
                command: "unknown.action".to_owned(),
            })
        );
    }

    #[test]
    fn every_permission_scope_maps_to_non_empty_capabilities() {
        let scopes = [
            PermissionScope::Storage,
            PermissionScope::Theme,
            PermissionScope::TabsRead,
            PermissionScope::TabsWrite,
            PermissionScope::TabsLayout,
            PermissionScope::PrivateTabs,
            PermissionScope::BookmarksRead,
            PermissionScope::HistoryRead,
            PermissionScope::SpacesRead,
            PermissionScope::BrowserStateRead,
            PermissionScope::Network,
            PermissionScope::Secrets,
            PermissionScope::Clipboard,
            PermissionScope::Chrome,
            PermissionScope::ChromeOverride,
            PermissionScope::WindowManagement,
            PermissionScope::DevTools,
            PermissionScope::Subprocess,
            PermissionScope::FileSystem,
            PermissionScope::EngineServices,
        ];
        for scope in scopes {
            assert!(!required_capabilities(scope).is_empty());
        }
        assert!(
            required_capabilities(PermissionScope::PrivateTabs)
                .contains(PluginCapability::PrivateWindows)
        );
        assert!(
            required_capabilities(PermissionScope::ChromeOverride)
                .contains(PluginCapability::UiOverrides)
        );
    }
}
