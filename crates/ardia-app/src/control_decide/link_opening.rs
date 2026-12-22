use ardia_state::air_traffic::LinkSource;
use ardia_state::automation_rules::HookSpec;

use super::{
    Found, LinkVerdict, deciding, hook_active, link_answer, link_applies, link_data, link_rule,
    program_data, request, serving_connection,
};
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn decide_link_then(
        &self,
        url: String,
        source: LinkSource,
        then: impl FnOnce(&AppCoordinator, Option<LinkVerdict>) + 'static,
    ) {
        self.decide_link_with_budget(url, source, true, then);
    }

    pub(crate) fn decide_link_with_budget(
        &self,
        url: String,
        source: LinkSource,
        can_wait: bool,
        then: impl FnOnce(&AppCoordinator, Option<LinkVerdict>) + 'static,
    ) {
        let state = self.store().snapshot();
        let (hooks, approvals) = self.active_decide_hooks();
        let active = |hook: &HookSpec| hook_active(&approvals, hook);
        let found = deciding(
            &hooks,
            &active,
            "link.opening",
            |h| link_applies(h, &url, &source),
            |h| link_rule(&state, h),
        );
        let shown = link_data(&url, &source);
        let hook = match found {
            None | Some(Found::Verdict(None)) => return then(self, None),
            Some(Found::Verdict(verdict)) => return then(self, verdict),
            Some(Found::Program(hook)) if !can_wait => {
                return then(self, serving_connection(&hook).map(|_| LinkVerdict::Drop));
            }
            Some(Found::Program(hook)) => hook,
        };
        let data = program_data(&hook, shown);
        let Some(asked) = request(&self.clock(), &hook, "link.opening", data) else {
            return then(self, None);
        };
        let me = self.weak();
        self.spawn(async move {
            let answer = asked.answer.await.ok().flatten();
            let Some(me) = me.upgrade() else {
                return;
            };
            let state = me.store().snapshot();
            let verdict = answer
                .filter(|a| !a.is_null())
                .and_then(|a| link_answer(&state, &a));
            then(&me, verdict);
        });
    }
}
