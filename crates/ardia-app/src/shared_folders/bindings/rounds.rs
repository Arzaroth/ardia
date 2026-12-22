use super::*;

impl SharedFolders {
    pub fn schedule(&self, profile: &ProfileId, key: &str, delay: Duration) {
        let mut plan = self.plan.lock();
        let at = Instant::now() + delay;
        let entry = plan
            .due
            .entry((profile.as_str().to_owned(), key.to_owned()))
            .or_insert(at);
        *entry = (*entry).min(at);
        drop(plan);
        self.wake.notify_all();
    }

    pub fn sync_all(&self, delay: Duration) {
        let refs: Vec<Ref> = self.folders.lock().keys().cloned().collect();
        for (profile, key) in refs {
            self.schedule(&ProfileId::new(profile.as_str()), &key, delay);
        }
    }

    pub fn note_store_change(&self) {
        if self.folders.lock().is_empty() {
            return;
        }
        self.plan.lock().check_local_at = Some(Instant::now() + LOCAL_SETTLE);
        self.wake.notify_all();
    }

    pub(crate) fn check_pending_remote(&self) {
        let mut plan = self.plan.lock();
        if plan.check_remote_at.take().is_none() || plan.stop {
            return;
        }
        let remote = std::mem::take(&mut plan.remote);
        drop(plan);
        self.check_remote(remote);
    }

    pub(super) fn check_remote(&self, remote: RemoteChanges) {
        let folders = self.watched_folders();
        let mut matched = HashSet::new();
        let mut due = HashSet::new();
        for (r, folder) in &folders {
            if remote.unnamed {
                break;
            }
            let root = platform::watch_path(folder);
            let resolved = crate::folder_watch::resolved(folder);
            let real = platform::watch_path(&resolved);
            for name in &remote.paths {
                let path = platform::watch_path(name);
                let Ok(rel) = path
                    .strip_prefix(&root)
                    .or_else(|_| path.strip_prefix(&real))
                else {
                    if root.starts_with(&path) || real.starts_with(&path) {
                        matched.insert(name);
                        due.insert(r);
                    }
                    continue;
                };
                matched.insert(name);
                let look = Look::at(Path::new(name));
                let bindings = self.folders.lock();
                if bindings.get(r).is_none_or(|f| f.path != *folder) {
                    due.insert(r);
                    break;
                }
                let mut seen = self.seen.lock();
                let stamps = seen.entry(r.clone()).or_default();
                if stamps.get(rel) != Some(&look) {
                    if stamps.len() >= MAX_ENTRIES && !stamps.contains_key(rel) {
                        stamps.clear();
                    }
                    stamps.insert(rel.to_owned(), look);
                    due.insert(r);
                }
            }
        }
        if remote.unnamed || matched.len() != remote.paths.len() {
            due.extend(folders.iter().map(|(r, _)| r));
        }
        for (profile, key) in due {
            ardia_telemetry::counts::count("shared_folder_watch_wakeups");
            self.schedule(&ProfileId::new(profile.as_str()), key, Duration::ZERO);
        }
    }

    fn check_local(&self) {
        let s = self.store.snapshot();
        let folders: Vec<(Ref, Folder)> = self
            .folders
            .lock()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for ((profile, key), folder) in folders {
            let profile_id = ProfileId::new(profile.as_str());
            let signature = match folder_place(&s, &profile_id, &key) {
                Place::Shown(group) => local_signature(&s, &group, &folder.base),
                Place::Hidden => "hidden".into(),
                Place::Gone => "gone".into(),
            };
            if self.signatures.lock().get(&(profile, key.clone())) != Some(&signature) {
                self.schedule(&profile_id, &key, Duration::ZERO);
            }
        }
    }

    fn upgrade_legacy(&self, profile: &ProfileId, key: &str) -> Option<Folder> {
        let was = self.bound(profile, key)?;
        if was.identity.is_some() {
            return Some(was);
        }
        match resolve(&was.path) {
            Err(FolderError::Refused(_)) => return None,
            Err(_) => {}
            Ok(found) => {
                let mut folders = self.folders.lock();
                if let Some(current) =
                    folders.get_mut(&(profile.as_str().to_owned(), key.to_owned()))
                    && *current == was
                {
                    current.path = found.path;
                    current.identity = Some(found.identity);
                }
                drop(folders);
                self.save();
            }
        }
        self.bound(profile, key)
    }

    pub fn round(&self, profile: &ProfileId, key: &str) {
        let Some(_pass) = self.admit() else {
            return;
        };
        let r = (profile.as_str().to_owned(), key.to_owned());
        let Some(folder) = self.upgrade_legacy(profile, key) else {
            return;
        };
        let place = folder_place(&self.store.snapshot(), profile, key);
        let Place::Shown(_) = place else {
            self.signatures.lock().insert(
                r.clone(),
                if place == Place::Gone {
                    "gone".into()
                } else {
                    "hidden".into()
                },
            );
            if place == Place::Gone {
                self.unbind(profile, key);
            } else {
                self.set_sync(&r, SharedFolderState::Paused);
            }
            return;
        };
        let mut stamps = Stamps::new();
        let ubiquity = self.ubiquity.as_ref();
        let listing = read_with_stamps(&folder.path, folder.identity, ubiquity, &mut stamps);
        let bindings = self.folders.lock();
        if bindings.get(&r) != Some(&folder) {
            self.schedule(profile, key, REMOTE_SETTLE);
            return;
        }
        let remote = match listing {
            Listing::Failed(problem) => {
                drop(bindings);
                return self.set_sync(&r, SharedFolderState::Error(problem));
            }
            Listing::Missing => {
                self.seen.lock().remove(&r);
                drop(bindings);
                let s = self.store.snapshot();
                if let Place::Shown(group) = folder_place(&s, profile, key) {
                    self.signatures
                        .lock()
                        .insert(r.clone(), local_signature(&s, &group, &folder.base));
                }
                return self.set_sync(&r, SharedFolderState::Missing);
            }
            Listing::Found(remote) => {
                let mut seen = self.seen.lock();
                for (path, look) in seen.remove(&r).unwrap_or_default() {
                    if look.is_none() && stamps.len() < MAX_ENTRIES {
                        stamps.entry(path).or_insert(None);
                    }
                }
                seen.insert(r.clone(), stamps);
                remote
            }
        };
        drop(bindings);
        let Some((mut level, waiting, group)) =
            self.merge_into_store(profile, key, &folder, &remote)
        else {
            self.schedule(profile, key, REMOTE_SETTLE);
            return;
        };
        let planned = sf::plan_files(&level, &folder.base, ardia_state::store::now_ms());
        let _ = &mut level;
        let settled = local_signature(&self.store.snapshot(), &group, &planned.base);
        if !self.store.flush(SAVE_WAIT) {
            self.schedule(profile, key, CONFLICT_RETRY);
            return self.set_sync(&r, SharedFolderState::Syncing);
        }
        if self.bound(profile, key).as_ref() != Some(&folder) {
            self.schedule(profile, key, REMOTE_SETTLE);
            return;
        }
        let conflicts = if planned.ops.is_empty() {
            Ok(Vec::new())
        } else {
            apply(&folder.path, folder.identity, &planned.ops, ubiquity)
        };
        let mut bindings = self.folders.lock();
        let Some(current) = bindings.get_mut(&r).filter(|f| **f == folder) else {
            self.schedule(profile, key, REMOTE_SETTLE);
            return;
        };
        if conflicts.as_ref().is_ok_and(Vec::is_empty) {
            current.base = planned.base;
        }
        drop(bindings);
        match conflicts {
            Err(problem) => self.set_sync(&r, SharedFolderState::Error(problem)),
            Ok(conflicts) if !conflicts.is_empty() => {
                self.schedule(profile, key, CONFLICT_RETRY);
                self.set_sync(&r, SharedFolderState::Syncing);
            }
            Ok(_) => {
                self.save();
                self.signatures.lock().insert(r.clone(), settled);
                self.plan.lock().check_local_at = Some(Instant::now());
                self.set_sync(
                    &r,
                    if waiting > 0 {
                        SharedFolderState::Waiting(waiting)
                    } else {
                        SharedFolderState::Synced
                    },
                );
            }
        }
    }

    fn merge_into_store(
        &self,
        profile: &ProfileId,
        key: &str,
        folder: &Folder,
        remote: &RemoteLevel,
    ) -> Option<(sf::TargetLevel, u32, GroupId)> {
        let profile = profile.clone();
        let key = key.to_owned();
        let base = folder.base.clone();
        let remote = remote.clone();
        let job = move |store: &BrowserStore,
                        dispatch: &dyn Fn(Action)|
              -> Option<(sf::TargetLevel, u32, GroupId)> {
            let s = store.snapshot();
            let Place::Shown(group) = folder_place(&s, &profile, &key) else {
                return None;
            };
            let mut names = HashMap::new();
            sf::known_names(&base, &mut names);
            let local = sf::local_folder(&s, &group, &names)?;
            let merged = sf::merge_folder(&base, &local.entries, &remote);
            let removals = sf::folder_removals(&s, &group, &merged.level, &local);
            if !removals.removed.is_empty() {
                dispatch(Action::CloseSyncedTabs {
                    tabs: removals.removed,
                });
            }
            let mut level = merged.level;
            let after = store.snapshot();
            if let Some((next, _)) = sf::with_folder(
                &s,
                &after,
                &group,
                &mut level,
                &local,
                store.ids(),
                ardia_state::store::now_ms(),
            ) {
                store.replace(next);
            }
            Some((level, merged.waiting, group))
        };
        match self.main.upgrade() {
            Some(main) => {
                if main.is_shutting_down() || self.plan.lock().stop {
                    return None;
                }
                let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                let given_up = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let skip = given_up.clone();
                main.post(move |coordinator| {
                    if skip.load(std::sync::atomic::Ordering::Acquire)
                        || coordinator.is_shutting_down()
                    {
                        return;
                    }
                    let dispatch = |action: Action| {
                        let _ = coordinator.dispatch_action(action);
                    };
                    let _ = sender.send(job(&coordinator.store, &dispatch));
                });
                drop(main);
                let answer = self.answer_unless_stopping(&receiver, Duration::from_secs(10));
                if answer.is_none() {
                    given_up.store(true, std::sync::atomic::Ordering::Release);
                }
                answer.flatten()
            }
            None => {
                let store = self.store.clone();
                let dispatch = |action: Action| {
                    let _ = store.dispatch(action);
                };
                job(&self.store, &dispatch)
            }
        }
    }
}

pub fn local_signature(s: &BrowserState, group: &GroupId, base: &[BaseEntry]) -> String {
    let mut names = HashMap::new();
    sf::known_names(base, &mut names);
    sf::local_folder(s, group, &names)
        .map_or_else(String::new, |f| LocalEntry::signature(&f.entries))
}

pub(super) fn run(me: Weak<SharedFolders>) {
    run_rounds(&me);
    if let Some(folders) = me.upgrade() {
        folders.watcher.stop();
        folders.plan.lock().running = false;
        folders.wake.notify_all();
    }
}

fn run_rounds(me: &Weak<SharedFolders>) {
    loop {
        let Some(folders) = me.upgrade() else { return };
        let (due, check_local, check_remote, poll) = {
            let folders_guard = folders.folders.lock();
            let has_folders = !folders_guard.is_empty();
            let mut plan = folders.plan.lock();
            drop(folders_guard);
            if plan.stop {
                return;
            }
            if std::mem::take(&mut plan.rewatch) {
                drop(plan);
                folders.watch_current_folders();
                continue;
            }
            if !has_folders {
                plan.next_poll = None;
            }
            let now = Instant::now();
            let next_poll = has_folders.then(|| *plan.next_poll.get_or_insert(now + POLL));
            let soonest = plan
                .due
                .values()
                .copied()
                .chain(plan.check_local_at)
                .chain(plan.check_remote_at)
                .chain(next_poll)
                .min();
            match soonest {
                Some(at) if at > now => {
                    folders.wake.wait_until(&mut plan, at);
                }
                None => {
                    folders.wake.wait(&mut plan);
                    continue;
                }
                Some(_) => {}
            }
            if plan.stop {
                return;
            }
            let now = Instant::now();
            let remote = plan.check_remote_at.is_some_and(|at| at <= now);
            let due: Vec<Ref> = plan
                .due
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(r, _)| r.clone())
                .collect();
            for r in &due {
                plan.due.remove(r);
            }
            let check = plan.check_local_at.is_some_and(|at| at <= now);
            if check {
                plan.check_local_at = None;
            }
            let poll = has_folders && plan.next_poll.is_some_and(|at| at <= now);
            if poll {
                plan.next_poll = Some(now + POLL);
            }
            (due, check, remote, poll)
        };
        if poll {
            folders.sync_all(Duration::ZERO);
        }
        if check_local {
            folders.check_local();
        }
        for (profile, key) in due {
            folders.round(&ProfileId::new(profile.as_str()), &key);
        }
        if check_remote {
            folders.check_pending_remote();
        }
        drop(folders);
    }
}

pub(super) fn watcher_for(me: Weak<SharedFolders>) -> crate::folder_watch::FolderWatcher {
    crate::folder_watch::FolderWatcher::with_raw_changed_paths(
        Duration::from_millis(200),
        Box::new(move |paths| {
            let Some(folders) = me.upgrade() else { return };
            let mut plan = folders.plan.lock();
            if plan.stop || plan.remote.unnamed {
                return;
            }
            let remote = &mut plan.remote;
            remote.unnamed = paths.is_empty()
                || paths.into_iter().any(|path| {
                    path.is_empty()
                        || (remote.paths.insert(path) && remote.paths.len() > MAX_ENTRIES)
                });
            if remote.unnamed {
                remote.paths.clear();
            }
            let at = Instant::now() + REMOTE_SETTLE;
            plan.check_remote_at = Some(plan.check_remote_at.map_or(at, |due| due.min(at)));
            folders.wake.notify_all();
        }),
    )
}
