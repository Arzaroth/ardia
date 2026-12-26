use std::fmt;
use std::path::Path;

use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSDate;

use super::helper::{Helper, Outcome};
use super::submission::{self, Gather};
use super::{
    Instant, MainThreadMarker, NSError, NSString, NSURL, Rc, RcBlock, RefCell, Retained, SendBox,
    WKContentRuleList, WKContentRuleListStore, compile_again, compile_finished, finish_loading,
    identifiers, isolate_uncompiled, on_main, remove_stale, store, user_filters, with,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Refused(String),
    Ended,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Refused(problem) => problem,
            Self::Ended => "WebKit stopped while it was compiling the content rules",
        })
    }
}

type Answer = Box<dyn FnOnce(Result<Retained<WKContentRuleList>, Failure>)>;

fn answer_once(answer: Answer) -> RcBlock<dyn Fn(*mut WKContentRuleList, *mut NSError)> {
    let answer = RefCell::new(Some(answer));
    RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        let Some(answer) = answer.borrow_mut().take() else {
            return;
        };
        answer(unsafe { Retained::retain(list) }.ok_or_else(|| {
            Failure::Refused(
                unsafe { error.as_ref() }
                    .map_or_else(|| "failed".into(), |e| e.localizedDescription().to_string()),
            )
        }));
    })
}

fn compile_here(store: &WKContentRuleListStore, name: &str, json: &str, answer: Answer) {
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str(name)),
            Some(&NSString::from_str(json)),
            Some(&answer_once(answer)),
        )
    };
}

fn look_up_stored(
    store: Retained<WKContentRuleListStore>,
    name: String,
    json: String,
    answer: Answer,
) {
    let looked_in = store.clone();
    let looked_for = NSString::from_str(&name);
    let found: Answer = Box::new(move |list| match list {
        Ok(list) => answer(Ok(list)),
        Err(problem) => {
            log::warn!("[blocker] a compiled WebKit rule list didn't load: {problem}");
            compile_here(&store, &name, &json, answer);
        }
    });
    unsafe {
        looked_in.lookUpContentRuleListForIdentifier_completionHandler(
            Some(&looked_for),
            Some(&answer_once(found)),
        )
    };
}

pub(super) fn open_store(folder: &Path) -> Option<Retained<WKContentRuleListStore>> {
    let folder = NSString::from_str(&folder.to_string_lossy());
    let url = NSURL::fileURLWithPath_isDirectory(&folder, true);
    unsafe { WKContentRuleListStore::storeWithURL(Some(&url), MainThreadMarker::new()?) }
}

fn run_main_loop_once() {
    let mode = NSString::from_str("kCFRunLoopDefaultMode");
    let until = NSDate::dateWithTimeIntervalSinceNow(1.0);
    unsafe {
        let main: Retained<AnyObject> = msg_send![class!(NSRunLoop), mainRunLoop];
        let _: bool = msg_send![&*main, runMode: &*mode, beforeDate: &*until];
    }
}

pub(super) fn compiler_in(
    folder: &Path,
) -> Option<impl FnMut(&str, &str) -> Result<(), String> + use<>> {
    let store = open_store(folder)?;
    Some(move |name: &str, json: &str| {
        let made = Rc::new(RefCell::new(None));
        let into = made.clone();
        compile_here(
            &store,
            name,
            json,
            Box::new(move |list| *into.borrow_mut() = Some(list.map(drop))),
        );
        loop {
            if let Some(made) = made.borrow_mut().take() {
                return made.map_err(|failure| failure.to_string());
            }
            autoreleasepool(|_| run_main_loop_once());
        }
    })
}

pub(super) struct Compiler {
    store: Retained<WKContentRuleListStore>,
    helper: Option<Helper>,
}

impl Compiler {
    pub(super) fn new(store: Retained<WKContentRuleListStore>) -> Self {
        let folder = with(|b| b.base.as_ref().map(|base| base.join("Store")));
        Self {
            store,
            helper: folder.map(Helper::start),
        }
    }

    pub(super) fn compile(
        &self,
        name: String,
        json: String,
        answer: impl FnOnce(Result<Retained<WKContentRuleList>, Failure>) + 'static,
    ) {
        let answer: Answer = Box::new(answer);
        let Some(helper) = &self.helper else {
            return compile_here(&self.store, &name, &json, answer);
        };
        let held = SendBox((self.store.clone(), answer));
        helper.compile(name.clone(), json, move |outcome| {
            on_main(move || {
                let held = held;
                let (store, answer) = held.0;
                match outcome {
                    Outcome::Stored(json) => look_up_stored(store, name, json, answer),
                    Outcome::Refused(problem) => answer(Err(Failure::Refused(problem))),
                    Outcome::Ended => answer(Err(Failure::Ended)),
                    Outcome::Unavailable(json) => compile_here(&store, &name, &json, answer),
                }
            });
        });
    }
}

pub(super) fn compile_lists(
    rulesets: Vec<String>,
    wanted: String,
    encoded: Vec<String>,
    started: Instant,
    user: Vec<ardia_content_rules::packer::NetworkRule>,
) {
    let user = Rc::new(user);
    let Some(store) = store() else {
        compile_finished(&wanted);
        return;
    };
    if encoded.is_empty() {
        compile_finished(&wanted);
        with(|b| b.last_error = Some(format!("no rules for {}", rulesets.join(","))));
        finish_loading(wanted, None);
        return;
    }
    let total = encoded.len();
    let names = Rc::new(identifiers(&wanted, total));
    let gather = Gather::new(total);
    let compiler = Rc::new(Compiler::new(store));
    let submit = move |index: usize, json: String, finished: submission::Submission| {
        let gather = gather.clone();
        let wanted = wanted.clone();
        let all_names = names.clone();
        let rulesets = rulesets.clone();
        let user = user.clone();
        let answered = move |list: Result<Retained<WKContentRuleList>, Failure>| {
            finished();
            let done = {
                let mut g = gather.borrow_mut();
                match list {
                    Ok(list) => {
                        g.found.insert(index, list);
                    }
                    Err(failure) => g.failed(failure),
                }
                g.left -= 1;
                g.left == 0
            };
            if !done {
                return;
            }
            if matches!(gather.borrow().failure, Some(Failure::Ended)) {
                compile_again(rulesets.to_vec(), wanted);
                return;
            }
            compile_finished(&wanted);
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            with(|b| b.last_compile_ms = ms);
            let (failure, lists) = {
                let mut g = gather.borrow_mut();
                let lists: Vec<_> = (0..total).filter_map(|i| g.found.remove(&i)).collect();
                (g.failure.take(), lists)
            };
            if let Some(failure) = failure {
                log::warn!("[blocker] WebKit rules didn't compile: {failure}");
                let failure = failure.to_string();
                if !user.is_empty() {
                    isolate_uncompiled(user.to_vec(), failure, wanted.clone());
                    return;
                }
                with(|b| b.last_error = Some(failure));
                finish_loading(wanted, None);
                return;
            }
            log::info!(
                "[blocker] WebKit rules for {} compiled in {ms:.0} ms",
                rulesets.join(",")
            );
            let previous = with(|b| {
                b.last_error = user_filters::rejection_message(&b.user, b.rejected_user.as_ref());
                b.lists_key.clone()
            });
            finish_loading(wanted.clone(), Some(lists));
            if with(|b| b.lists_key == wanted) {
                remove_stale(all_names.iter().cloned().collect(), previous);
            }
        };
        compiler.compile(names[index].clone(), json, answered);
    };
    submission::submit_lists(encoded, submit);
}
