use super::*;
use crate::sync_api::{BillingState, BillingView};

#[derive(Default)]
pub(super) struct BillingUi {
    pub(super) status: Option<BillingView>,
    pub(super) busy: bool,
    pub(super) dismissed: bool,
    pub(super) error: Option<String>,
}

fn can_sync(status: &BillingView) -> bool {
    matches!(
        status.state,
        BillingState::Active | BillingState::Grace | BillingState::Free
    )
}

pub(super) fn check(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let status = &view.sync_status;
    if !status.enabled && !status.engine.pending_subscription()
        || status
            .folder
            .as_deref()
            .and_then(crate::sync_api::relay_url)
            .is_none()
    {
        view.sync.billing = BillingUi::default();
        return;
    }
    request_status(view, false, cx);
}

fn request_status(
    view: &mut SettingsWindowView,
    refresh: bool,
    cx: &mut Context<SettingsWindowView>,
) {
    let folder = view.sync_status.folder.clone();
    let pending = view.sync_status.engine.pending_subscription();
    if refresh || pending {
        view.sync.billing.busy = true;
        view.sync.failure = None;
        view.sync.billing.error = None;
    }
    ask(
        view,
        SyncAction::CheckBilling,
        cx,
        move |view, answer, cx| {
            if refresh || pending {
                view.sync.billing.busy = false;
            }
            if view.sync_status.folder != folder
                || view.sync_status.engine.pending_subscription() != pending
            {
                return;
            }
            match answer {
                SyncAnswer::Billing(status) => {
                    let active = can_sync(&status);
                    view.sync.billing.status = Some(status);
                    view.sync.billing.error = None;
                    if refresh && pending && active {
                        turn_on(view, folder, cx);
                    } else if refresh && pending {
                        view.sync.billing.error = Some(
                            "Payment hasn’t been confirmed yet. Try Refresh again in a moment."
                                .into(),
                        );
                    } else if refresh && active {
                        ask(view, SyncAction::SyncNow, cx, |_, _, _| {});
                    }
                }
                SyncAnswer::Failed(problem) if refresh || pending => {
                    view.sync.billing.error = Some(problem)
                }
                _ => {}
            }
        },
    );
}

pub(super) fn handle(
    view: &mut SettingsWindowView,
    command: &str,
    cx: &mut Context<SettingsWindowView>,
) -> bool {
    let busy = view.sync.billing.busy || view.sync.turning_on;
    match command {
        "billingCheckout" | "billingPortal" if !busy => {
            let action = if command == "billingCheckout" {
                SyncAction::OpenBillingCheckout
            } else {
                SyncAction::OpenBillingPortal
            };
            view.sync.billing.busy = true;
            view.sync.billing.error = None;
            view.sync.failure = None;
            ask(view, action, cx, |view, answer, _| {
                view.sync.billing.busy = false;
                if let SyncAnswer::Failed(problem) = answer {
                    view.sync.billing.error = Some(problem);
                }
            });
        }
        "billingRefresh" if !busy => request_status(view, true, cx),
        "billingCancel" if !busy => {
            view.sync.billing.dismissed = true;
            view.sync.billing.error = None;
            view.sync.failure = None;
            cx.notify();
        }
        _ => return false,
    }
    true
}

pub(super) fn setup_row(view: &SettingsWindowView, p: &Palette) -> AnyElement {
    let busy = view.sync.billing.busy || view.sync.turning_on;
    let active = view.sync.billing.status.as_ref().is_some_and(can_sync);
    let mut buttons = vec![button(
        view,
        "sync-billing-cancel",
        "Not Now",
        ButtonKind::Plain,
        busy,
        cmd("billingCancel"),
    )];
    if !active {
        buttons.push(button(
            view,
            "sync-billing-checkout",
            "Subscribe…",
            ButtonKind::Primary,
            busy,
            cmd("billingCheckout"),
        ));
    }
    buttons.push(button(
        view,
        "sync-billing-refresh",
        if active { "Finish Setup" } else { "Refresh" },
        if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Plain
        },
        busy,
        cmd("billingRefresh"),
    ));
    let detail = if view.sync.turning_on {
        "Finishing setup…"
    } else if active {
        "Your subscription is active. Finish setup to turn on sync."
    } else {
        "Sync is off. Subscribe, then return here and select Refresh to finish setup."
    };
    row(
        p,
        Some(sync_icon(false, p)),
        Some("Ardia Sync".into()),
        Some(detail.into()),
        buttons,
    )
}

pub(super) fn subscription_row(
    view: &SettingsWindowView,
    p: &Palette,
    uses_relay: bool,
) -> Option<AnyElement> {
    if !uses_relay {
        return None;
    }
    let payment_error = view
        .sync_status
        .engine
        .error
        .as_deref()
        .is_some_and(|e| e.contains("subscription"));
    let billing = view.sync.billing.status.as_ref();
    let state = billing.map(|b| b.state).unwrap_or(if payment_error {
        BillingState::Expired
    } else {
        BillingState::Free
    });
    let busy = view.sync.billing.busy;
    let (detail, buttons) = match state {
        BillingState::Free => return None,
        BillingState::Active => {
            let detail = if billing.is_some_and(|b| b.cancel_at_period_end) {
                "Active — cancels at the end of the current billing period."
            } else {
                "Active — instant encrypted sync across all paired devices."
            };
            (
                detail,
                vec![button(
                    view,
                    "sync-billing-portal",
                    if busy {
                        "Opening…"
                    } else {
                        "Manage Billing…"
                    },
                    ButtonKind::Plain,
                    busy,
                    cmd("billingPortal"),
                )],
            )
        }
        BillingState::Grace => (
            "Payment needed — sync stays active during your 7-day grace window.",
            vec![button(
                view,
                "sync-billing-portal",
                if busy {
                    "Opening…"
                } else {
                    "Update Billing…"
                },
                ButtonKind::Primary,
                busy,
                cmd("billingPortal"),
            )],
        ),
        BillingState::Expired | BillingState::Required => {
            let label = if state == BillingState::Required {
                "Subscribe…"
            } else {
                "Renew Subscription…"
            };
            (
                "Read-only mode — your synced data is safe to read. Subscribe to resume uploading changes.",
                vec![
                    button(
                        view,
                        "sync-billing-checkout",
                        if busy { "Opening…" } else { label },
                        ButtonKind::Primary,
                        busy,
                        cmd("billingCheckout"),
                    ),
                    button(
                        view,
                        "sync-billing-refresh",
                        "Refresh",
                        ButtonKind::Plain,
                        busy,
                        cmd("billingRefresh"),
                    ),
                ],
            )
        }
    };
    Some(row(
        p,
        None,
        Some("Subscription".into()),
        Some(detail.to_owned()),
        buttons,
    ))
}
