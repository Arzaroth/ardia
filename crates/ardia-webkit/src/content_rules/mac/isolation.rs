use super::{
    Bisect, Finish, NSError, NSString, Rc, RcBlock, RefCell, RejectedUserFilters, Retained,
    WKContentRuleListStore,
    compiling::{Compiler, Failure},
    finish_loading, store, user_filters, with,
};
use std::cell::Cell;

use ardia_content_rules::{
    CHECK_PREFIX, compile_guard::MOST_UNFINISHED_ATTEMPTS, packer::NetworkRule,
};

fn reject_user(digest: String, error: String, rules: Vec<String>) {
    let rejected = RejectedUserFilters {
        digest,
        error,
        rules: Some(rules),
    };
    let base = with(|b| {
        b.user_edited = true;
        b.rejected_user = Some(rejected.clone());
        b.base.clone()
    });
    if let Some(base) = base {
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&base);
            if let Ok(data) = serde_json::to_vec(&rejected) {
                let _ = std::fs::write(base.join("user-filters-rejected.json"), data);
            }
        });
    }
}

struct Isolation {
    store: Retained<WKContentRuleListStore>,
    compiler: RefCell<Rc<Compiler>>,
    search: RefCell<Bisect>,
    checks: Cell<usize>,
    ended: Cell<u32>,
    rules: Rc<Vec<NetworkRule>>,
    finish: Finish,
    give_up: Box<dyn Fn()>,
}

impl Isolation {
    fn step(self: Rc<Self>) {
        let Some(range) = self.search.borrow().next() else {
            let done = self.search.borrow().clone();
            return (self.finish)(&done, self.checks.get());
        };
        self.checks.set(self.checks.get() + 1);
        let identifier = format!("{CHECK_PREFIX}{}", self.checks.get());
        let json = format!(
            "[{}]",
            self.rules[range.clone()]
                .iter()
                .map(|r| r.json.as_str())
                .collect::<Vec<_>>()
                .join(",")
        );
        let removed = identifier.clone();
        let compiler = self.compiler.borrow().clone();
        compiler.compile(identifier, json, move |list| {
            let done = RcBlock::new(|_: *mut NSError| {});
            unsafe {
                self.store
                    .removeContentRuleListForIdentifier_completionHandler(
                        Some(&NSString::from_str(&removed)),
                        Some(&done),
                    )
            };
            let compiled = match list {
                Ok(_) => true,
                Err(Failure::Refused(_)) => false,
                Err(Failure::Ended) => return self.step_again(),
            };
            self.search.borrow_mut().record(range, compiled);
            self.step();
        });
    }

    fn step_again(self: Rc<Self>) {
        self.ended.set(self.ended.get() + 1);
        if self.ended.get() >= MOST_UNFINISHED_ATTEMPTS {
            return (self.give_up)();
        }
        self.compiler
            .replace(Rc::new(Compiler::new(self.store.clone())));
        self.step();
    }
}

pub(super) fn isolate_uncompiled(rules: Vec<NetworkRule>, error: String, wanted: String) {
    let Some(store) = store() else {
        finish_loading(wanted, None);
        return;
    };
    let digest = with(|b| b.user.digest.clone());
    let earlier: Vec<String> = with(|b| {
        b.rejected_user
            .as_ref()
            .filter(|r| r.digest == digest)
            .and_then(|r| r.rules.clone())
            .unwrap_or_default()
    });
    let rules = Rc::new(rules);
    let left_alone = wanted.clone();
    let give_up = Box::new(move || {
        with(|b| b.last_error = Some(Failure::Ended.to_string()));
        finish_loading(left_alone.clone(), None);
    });
    let finish_rules = rules.clone();
    let finish: Finish = Rc::new(move |search: &Bisect, checks: usize| {
        let found: Vec<String> = search
            .rejected()
            .into_iter()
            .filter_map(|i| finish_rules.get(i).map(|r| r.json.clone()))
            .collect();
        let dropped = if found.is_empty() {
            finish_rules.iter().map(|r| r.json.clone()).collect()
        } else {
            found
        };
        log::info!(
            "[blocker] {} of {} user filters didn't compile ({checks} checks)",
            dropped.len(),
            finish_rules.len()
        );
        if with(|b| b.user.digest != digest) {
            finish_loading(wanted.clone(), None);
            return;
        }
        let mut all = earlier.clone();
        all.extend(dropped);
        reject_user(digest.clone(), error.clone(), all);
        with(|b| {
            b.last_error = Some(
                user_filters::rejection_message(&b.user, b.rejected_user.as_ref())
                    .unwrap_or_else(|| error.clone()),
            )
        });
        finish_loading(wanted.clone(), None);
    });
    Rc::new(Isolation {
        compiler: RefCell::new(Rc::new(Compiler::new(store.clone()))),
        store,
        search: RefCell::new(Bisect::new(rules.len())),
        checks: Cell::new(0),
        ended: Cell::new(0),
        rules,
        finish,
        give_up,
    })
    .step();
}
