use super::*;
use ardia_sync::adapters::history::SAME_VISIT_MS;

pub(super) const HISTORY_BATCH: usize = crate::import_readers::PAGE_VISITS;
const COOKIE_BATCH: usize = 500;
const AUTOFILL_BATCH: usize = 500;

pub(super) fn history_batches(entries: Vec<HistoryEntry>) -> Vec<Vec<HistoryEntry>> {
    let mut batches: Vec<Vec<HistoryEntry>> = Vec::new();
    let mut room = 0;
    for mut entry in entries {
        entry.visit_times.retain(|at| at.is_finite() && *at > 0.0);
        let visits = entry.visit_times.len();
        if visits == 0 || !crate::import_readers::is_web_url(&entry.url) {
            continue;
        }
        if visits > room {
            batches.push(Vec::new());
            room = HISTORY_BATCH;
        }
        room = room.saturating_sub(visits);
        if let Some(batch) = batches.last_mut() {
            batch.push(entry);
        }
    }
    batches
}

pub(super) fn saved_origin(credential: &Credential) -> Option<String> {
    if credential.password.is_empty() {
        return None;
    }
    let source = match credential.realm.as_deref() {
        Some(realm) if realm.starts_with("http") => realm,
        _ => credential.url.as_str(),
    };
    let origin = crate::settings_services::origin_of_login(source);
    if origin.is_empty() {
        return None;
    }
    let lower = origin.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Some(origin);
    }
    let parsed = url::Url::parse(&origin).ok()?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.host().is_none() {
        return None;
    }
    Some(parsed.origin().ascii_serialization())
}

impl AppCoordinator {
    fn import_services(
        &self,
        profile: &ProfileId,
    ) -> Option<(Arc<dyn ardia_engine::BrowserEngine>, String)> {
        let engine = self.engine()?;
        let dir = self.service_profile_dir(profile)?;
        Some((engine, dir))
    }

    pub(super) fn import_history(
        &self,
        profile: &ProfileId,
        entries: Vec<HistoryEntry>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Pending, String> {
        let batches = history_batches(entries);
        if batches.is_empty() {
            return Ok(Box::pin(async { (0, Vec::new()) }));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let consent = ardia_telemetry::counts::consent_in_scope();
        let known = self.store.snapshot().history_of(profile).cloned();
        let mut seen = HashSet::new();
        let fresh_counts: Vec<usize> = batches
            .iter()
            .map(|batch| {
                batch
                    .iter()
                    .filter(|e| {
                        known.as_ref().is_none_or(|h| h.get(&e.url).is_none())
                            && seen.insert(e.url.as_str())
                    })
                    .count()
            })
            .collect();
        let cancel = Arc::clone(cancel);
        let (app, into) = (self.weak(), profile.clone());
        Ok(Box::pin(async move {
            let (mut landed, mut problems) = (0, Vec::new());
            let mut changed = false;
            for (batch, fresh) in batches.iter().zip(fresh_counts) {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                ardia_telemetry::counts::add_for(consent.as_ref(), "import_history_batches", 1);
                let wire: Vec<Value> = batch.iter().map(HistoryEntry::wire).collect();
                let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
                    .history()
                    .add(Value::Array(wire), SAME_VISIT_MS as f64);
                match reply.await {
                    Ok(_) => {
                        landed += fresh;
                        changed = true;
                    }
                    Err(problem) => {
                        ardia_telemetry::counts::add_for(
                            consent.as_ref(),
                            "import_history_batches_failed",
                            1,
                        );
                        log::warn!("history didn't import: {problem}");
                        problems.push(problem.to_string());
                    }
                }
            }
            if changed && let Some(app) = app.upgrade() {
                app.reload_engine_history(&into);
            }
            (landed, problems)
        }))
    }

    pub(super) fn import_passwords(
        &self,
        profile: &ProfileId,
        credentials: Vec<Credential>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Pending, String> {
        if credentials.is_empty() {
            return Ok(Box::pin(async { (0, Vec::new()) }));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let consent = ardia_telemetry::counts::consent_in_scope();
        let cancel = Arc::clone(cancel);
        Ok(Box::pin(async move {
            let (mut saved, mut other) = (0u64, 0u64);
            let mut problems = Vec::new();
            for credential in credentials {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let Some(origin) = saved_origin(&credential) else {
                    continue;
                };
                let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
                    .passwords()
                    .add(&origin, &credential.username, credential.password);
                match reply.await {
                    Ok(_) => saved += 1,
                    Err(problem) => {
                        other += 1;
                        log::debug!("a password didn't import: {problem}");
                        if problems.is_empty() {
                            problems.push(problem.to_string());
                        }
                    }
                }
            }
            let mut props = serde_json::Map::new();
            props.insert("source".into(), serde_json::json!("browser"));
            props.insert("tried".into(), serde_json::json!(saved + other));
            props.insert("saved".into(), serde_json::json!(saved));
            props.insert("refused".into(), serde_json::json!(0));
            props.insert("not_landed".into(), serde_json::json!(0));
            props.insert("other".into(), serde_json::json!(other));
            ardia_telemetry::capture_for("password_import", props, consent.as_ref());
            (saved as usize, problems)
        }))
    }

    pub(super) fn import_autofill(
        &self,
        profile: &ProfileId,
        addresses: Vec<crate::import_readers::ImportedAddress>,
        cards: Vec<crate::import_readers::ImportedCard>,
        cancel: &Arc<AtomicBool>,
        addresses_landed: std::rc::Rc<std::cell::Cell<usize>>,
    ) -> Result<Pending, String> {
        let addresses: Vec<_> = addresses.into_iter().filter(|a| !a.is_empty()).collect();
        let cards: Vec<_> = cards
            .into_iter()
            .filter(|card| crate::import_readers::card_digit_count(&card.number).is_some())
            .collect();
        if addresses.is_empty() && cards.is_empty() {
            return Ok(landed(0));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let cancel = Arc::clone(cancel);
        Ok(Box::pin(async move {
            let (mut made, mut problems) = (0usize, Vec::new());
            let mut start = 0;
            while start < addresses.len().max(cards.len()) {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let slice = |len: usize| start.min(len)..(start + AUTOFILL_BATCH).min(len);
                let wire = crate::import_readers::autofill_wire(
                    &addresses[slice(addresses.len())],
                    &cards[slice(cards.len())],
                );
                start += AUTOFILL_BATCH;
                let Ok(data) = serde_json::from_str::<Value>(&wire) else {
                    problems.push("the cards couldn't be prepared".to_owned());
                    break;
                };
                match ardia_engine::Services::new(engine.as_ref(), &dir)
                    .autofill()
                    .import(data)
                    .await
                {
                    Ok(reply) => {
                        let field = |key: &str| {
                            reply.get(key).and_then(Value::as_u64).unwrap_or(0) as usize
                        };
                        addresses_landed.set(addresses_landed.get() + field("addresses"));
                        made += field("addresses") + field("cards");
                    }
                    Err(problem) => {
                        log::warn!("cards didn't import: {problem}");
                        problems.push(problem.to_string());
                        break;
                    }
                }
            }
            (made, problems)
        }))
    }

    pub(super) fn import_cookies(
        &self,
        profile: &ProfileId,
        cookies: Vec<Cookie>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Pending, String> {
        if cookies.is_empty() {
            return Ok(Box::pin(async { (0, Vec::new()) }));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let consent = ardia_telemetry::counts::consent_in_scope();
        let cancel = Arc::clone(cancel);
        Ok(Box::pin(async move {
            let (mut landed, mut problems) = (0, Vec::new());
            for batch in cookies.chunks(COOKIE_BATCH) {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let wire: Vec<Value> = batch.iter().map(Cookie::wire).collect();
                let reply = ardia_engine::Services::new(engine.as_ref(), &dir).call_secret(
                    "ac_cookies_import",
                    json!({ "cookies": wire, "replaceOlder": false }),
                );
                match reply.await {
                    Ok(reply) => {
                        let count = |key: &str| reply.get(key).and_then(Value::as_u64).unwrap_or(0);
                        landed += count("imported") as usize;
                        ardia_telemetry::counts::add_for(
                            consent.as_ref(),
                            "import_cookies_rejected",
                            count("rejected"),
                        );
                    }
                    Err(problem) => {
                        log::warn!("cookies didn't import: {problem}");
                        problems.push(problem.to_string());
                        break;
                    }
                }
            }
            (landed, problems)
        }))
    }
}
