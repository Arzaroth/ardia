use gpui::{AnyElement, App, Context, Entity, ParentElement, Styled, Window, div, prelude::*};

use super::{
    COMPUTER, SyncSheet, ask, button, cmd, command, dialog_actions, reload_folder, sheet_title,
};
use crate::look::Palette;
use crate::primitives::controls::{ButtonKind, PushButton};
use crate::primitives::sheets::Dialog;
use crate::primitives::text_input::{InputEvent, TextInput, focus_input};
use crate::primitives::tokens::{SheetSize, space};
use crate::scale::px;
use crate::settings::SettingsWindowView;
use crate::sync_api::{
    FolderInfo, S3Field, S3Form, S3Refusal, S3Secret, SyncAction, SyncAnswer, google_drive_account,
    s3_location_id,
};

const ENDPOINT: &str = "Endpoint";
const REGION: &str = "Region";
const BUCKET: &str = "Bucket";
const PREFIX: &str = "Folder in the bucket (optional)";
const ACCESS_KEY_ID: &str = "Access key ID";
const SECRET_ACCESS_KEY: &str = "Secret access key";

#[derive(Clone, Debug, Default)]
pub struct S3Sheet {
    pub busy: bool,
    pub refusal: Option<S3Refusal>,
}

impl S3Sheet {
    pub fn marks(&self, field: S3Field) -> bool {
        self.refusal
            .as_ref()
            .is_some_and(|refusal| refusal.fields.contains(&field))
    }
}

#[derive(Default)]
pub struct S3Ui {
    pub inputs: Option<S3Inputs>,
    watch: Vec<gpui::Subscription>,
}

#[derive(Clone)]
pub struct S3Inputs {
    pub endpoint: Entity<TextInput>,
    pub region: Entity<TextInput>,
    pub bucket: Entity<TextInput>,
    pub prefix: Entity<TextInput>,
    pub access_key_id: Entity<TextInput>,
    pub secret_access_key: Entity<TextInput>,
}

impl S3Inputs {
    pub(super) fn fields(&self) -> [(S3Field, &'static str, &'static str, &Entity<TextInput>); 6] {
        [
            (
                S3Field::Endpoint,
                ENDPOINT,
                "sync-s3-endpoint",
                &self.endpoint,
            ),
            (S3Field::Region, REGION, "sync-s3-region", &self.region),
            (S3Field::Bucket, BUCKET, "sync-s3-bucket", &self.bucket),
            (S3Field::Prefix, PREFIX, "sync-s3-prefix", &self.prefix),
            (
                S3Field::AccessKeyId,
                ACCESS_KEY_ID,
                "sync-s3-key-id",
                &self.access_key_id,
            ),
            (
                S3Field::SecretAccessKey,
                SECRET_ACCESS_KEY,
                "sync-s3-secret",
                &self.secret_access_key,
            ),
        ]
    }

    fn form(&self, cx: &App) -> S3Form {
        let text = |input: &Entity<TextInput>| input.read(cx).text().trim().to_owned();
        S3Form {
            endpoint: text(&self.endpoint),
            region: text(&self.region),
            bucket: text(&self.bucket),
            prefix: text(&self.prefix),
            access_key_id: text(&self.access_key_id),
            secret_access_key: S3Secret::new(self.secret_access_key.read(cx).text().to_owned()),
        }
    }

    fn filled(&self, cx: &App) -> bool {
        let form = self.form(cx);
        ![
            form.endpoint.as_str(),
            form.region.as_str(),
            form.bucket.as_str(),
            form.access_key_id.as_str(),
            form.secret_access_key.0.as_str(),
        ]
        .iter()
        .any(|field| field.trim().is_empty())
    }
}

fn prepare(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let inputs = inputs(view, window, cx);
    inputs
        .secret_access_key
        .update(cx, |input, cx| input.set_text("", false, cx));
    let first = inputs.endpoint.clone();
    cx.defer_in(window, move |_, window, cx| focus_input(&first, window, cx));
}

pub(super) fn open(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    super::open(view, SyncSheet::S3(S3Sheet::default()), window, cx);
    prepare(view, window, cx);
}

pub(super) fn remote_label(location: &str) -> Option<&'static str> {
    if google_drive_account(location).is_some() {
        Some("Google Drive")
    } else {
        s3_location_id(location).map(|_| "S3 storage")
    }
}

pub(super) fn delete_subtitle(folder: Option<&str>) -> String {
    match folder.and_then(remote_label) {
        Some("Google Drive") => "Remove the shared sync from Google Drive? This stops sync on all devices. Uploads that were already in progress can leave encrypted files in Drive. Your data on each device stays.".into(),
        Some(_) => "Remove the shared sync from your S3 bucket? This stops sync on all devices. Uploads that were already in progress can leave encrypted files in the bucket. Your data on each device stays.".into(),
        None => crate::platform_copy::current_sync_delete_subtitle(),
    }
}

pub(super) fn drive_rows(
    view: &SettingsWindowView,
    p: &Palette,
    info: Option<&FolderInfo>,
    busy: bool,
) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    if crate::sync_api::google_drive_offered() {
        let choosing = view.sync.choosing_google_drive;
        rows.push(super::row(
            p,
            None,
            Some("Sync location".into()),
            info.map(super::label_of),
            vec![
                button(
                    view,
                    "sync-choose-folder",
                    "Choose Folder…",
                    ButtonKind::Plain,
                    choosing,
                    cmd("chooseFolder"),
                ),
                button(
                    view,
                    "sync-choose-drive",
                    if choosing {
                        "Signing In…"
                    } else {
                        "Use Google Drive…"
                    },
                    ButtonKind::Plain,
                    choosing || busy,
                    cmd("chooseGoogleDrive"),
                ),
            ],
        ));
    }
    if crate::sync_api::google_drive_offered()
        && info.is_some_and(|info| info.drive_cleanup_pending)
    {
        let choosing = view.sync.choosing_google_drive;
        rows.push(super::row(
            p,
            None,
            Some("Google Drive cleanup".into()),
            Some(format!(
                "Your {COMPUTER} still has a cleanup request for your Google Drive sync."
            )),
            vec![button(
                view,
                "sync-finish-drive-cleanup",
                "Retry…",
                ButtonKind::Plain,
                choosing,
                cmd("finishDriveCleanup"),
            )],
        ));
    }
    rows
}

fn inputs(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) -> S3Inputs {
    if let Some(inputs) = view.sync.s3.inputs.clone() {
        return inputs;
    }
    let style = crate::primitives::text_input::text_field_style(&view.look);
    let mut make = |label: &'static str, placeholder: &'static str, secure: bool| {
        let input = cx.new(|cx| {
            TextInput::exact(placeholder, cx)
                .tab_to_next()
                .labelled(label)
        });
        input.update(cx, |input, cx| {
            input.set_style(style, cx);
            input.set_secure(secure, cx);
        });
        view.sync.s3.watch.push(cx.subscribe_in(
            &input,
            window,
            |view, _, event: &InputEvent, window, cx| match event {
                InputEvent::Changed { .. } => {
                    if let Some(SyncSheet::S3(S3Sheet { refusal, .. })) = view.sync.sheet.as_mut() {
                        *refusal = None;
                    }
                    cx.notify();
                }
                InputEvent::Submit(_) => {
                    connect(view, cx);
                }
                InputEvent::Cancel => view.dismiss_top(window, cx),
                _ => {}
            },
        ));
        input
    };
    let inputs = S3Inputs {
        endpoint: make(
            ENDPOINT,
            "https://<account>.r2.cloudflarestorage.com",
            false,
        ),
        region: make(REGION, "auto", false),
        bucket: make(BUCKET, "ardia-sync", false),
        prefix: make(PREFIX, "laptop", false),
        access_key_id: make(ACCESS_KEY_ID, "", false),
        secret_access_key: make(SECRET_ACCESS_KEY, "", true),
    };
    view.sync.s3.inputs = Some(inputs.clone());
    inputs
}

pub(super) fn connect(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let Some(inputs) = view.sync.s3.inputs.clone() else {
        return;
    };
    let Some(SyncSheet::S3(S3Sheet { busy, refusal })) = view.sync.sheet.as_mut() else {
        return;
    };
    if *busy || !inputs.filled(cx) {
        return;
    }
    *busy = true;
    *refusal = None;
    cx.notify();
    let generation = view.sync.sheet_generation;
    ask(
        view,
        SyncAction::ChooseS3(inputs.form(cx)),
        cx,
        move |view, answer, cx| {
            if view.sync.sheet_generation != generation {
                view.sync.seen = None;
                reload_folder(view, cx);
                return;
            }
            let Some(SyncSheet::S3(S3Sheet { busy, refusal })) = view.sync.sheet.as_mut() else {
                return;
            };
            *busy = false;
            match answer {
                SyncAnswer::Path(Some(_)) => {
                    inputs
                        .secret_access_key
                        .update(cx, |input, cx| input.set_text("", false, cx));
                    view.sync.sheet = None;
                    view.sync.failure = None;
                    view.sync.seen = None;
                    reload_folder(view, cx);
                }
                SyncAnswer::S3Refused(problem) => *refusal = Some(problem),
                SyncAnswer::Failed(problem) => *refusal = Some(S3Refusal::new(problem, &[])),
                _ => {}
            }
        },
    );
}

pub(super) fn sheet(view: &SettingsWindowView, state: S3Sheet, cx: &App) -> AnyElement {
    let p = view.look.p;
    let Some(inputs) = view.sync.s3.inputs.clone() else {
        return div().into_any_element();
    };
    let filled = inputs.filled(cx);
    let fields = inputs.fields().map(|(field, label, selector, input)| {
        let refused = state.marks(field);
        div()
            .child(crate::primitives::sheets::sheet_label(&p).child(crate::i18n::t(label)))
            .child(
                crate::primitives::controls::text_field(input, &p, refused)
                    .debug_selector(move || selector.into())
                    .w_full(),
            )
            .into_any_element()
    });
    let mut sheet = Dialog::sheet("sync-s3-sheet", SheetSize::M, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(sheet_title(
            "Use S3 Storage",
            Some(format!(
                "Sync through a bucket on Cloudflare R2, Backblaze B2, MinIO or any S3-compatible service. Everything is encrypted on this {COMPUTER} before it’s uploaded."
            ).into()),
            None,
            &p,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S))
                .children(fields),
        );
    if let Some(refusal) = state.refusal {
        sheet = sheet.child(crate::primitives::sheets::sheet_message(
            p.destructive,
            "sync-s3-error",
            refusal.message,
        ));
    }
    sheet
        .child(dialog_actions(
            None,
            None,
            [
                button(
                    view,
                    "sync-s3-cancel",
                    "Cancel",
                    ButtonKind::Plain,
                    false,
                    cmd("close"),
                ),
                div()
                    .debug_selector(|| "sync-s3-connect".into())
                    .child(
                        PushButton::new("sync-s3-connect", "Connect", &p)
                            .kind(ButtonKind::Primary)
                            .loading(state.busy)
                            .disabled(!filled)
                            .on_click(view.emit.click(command("s3Connect"))),
                    )
                    .into_any_element(),
            ],
            &p,
        ))
        .into_any_element()
}
