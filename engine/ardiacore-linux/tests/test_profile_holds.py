import unittest

from support import LINUX, ROOT, compile_and_run, inline_body

HOST = (LINUX / 'ac_linux_app_host.cc').read_text()


class ProfileHoldTests(unittest.TestCase):
    def needs(self, body, needle, why):
        self.assertTrue(needle in body, f'{why}: expected {needle!r}')

    def body(self, signature):
        self.needs(HOST, signature, 'the host lacks a function the hold needs')
        return inline_body(HOST, signature)

    def between(self, text, start, end):
        self.needs(text, start, 'the host code the hold hooks into moved')
        begin = text.index(start)
        self.needs(text[begin:], end, 'the host code the hold hooks into moved')
        return text[begin:text.index(end, begin)]

    def at(self, text, needle):
        self.needs(text, needle, 'the host code lacks a step the hold needs')
        return text.index(needle)

    def test_a_profile_stays_loaded_while_a_window_that_shows_it_holds_it(self):
        output = compile_and_run(self, 'profile-holds', [
            ROOT / 'tests/profile_holds_test.cc', LINUX / 'ac_linux_app_core.cc',
        ])
        self.assertEqual(output, 'ok\n')

    def test_a_page_made_for_a_window_holds_the_profile_before_its_last_tab_can_close(self):
        new_page = self.body('  Browser* NewPage(uint64_t parent, Profile* profile) {')
        taken = 'hosted.took_hold = HoldProfileForWindow(parent, profile);'
        self.needs(new_page, taken, 'NewPage does not hold the window\'s profile')
        self.assertLess(self.at(new_page, 'core_.CreateHostedBrowser(profile, this)'), self.at(new_page, taken))
        self.assertLess(self.at(new_page, taken), self.at(new_page, 'hosted_[browser] = hosted;'))

    def test_a_tab_moved_whole_into_a_window_and_a_tab_shown_there_hold_the_profile_too(self):
        place = self.body('  bool PlaceTabInParent(content::WebContents* contents,')
        reparent = self.between(place, 'if (owns_browser && from->GetTabStripModel()->count() == 1) {', 'return true;')
        self.needs(reparent, 'current->second.parent = parent;', 'the reparent branch moved')
        self.needs(reparent, 'HoldProfileForWindow(parent, profile);', 'a tab moved whole into a window does not hold its profile')
        self.assertLess(self.at(reparent, 'current->second.parent = parent;'),
                        self.at(reparent, 'HoldProfileForWindow(parent, profile);'))
        show = self.between(HOST, 'base::DictValue ShowTab(const base::DictValue& args, uint64_t parent) {',
                       'base::DictValue CloseTab(')
        self.needs(show, 'hosted.parent = parent;', 'ShowTab moved')
        self.needs(show, 'HoldProfileForWindow(parent, browser->GetProfile());', 'a tab shown in a window does not hold its profile')
        self.assertLess(self.at(show, 'hosted.parent = parent;'),
                        self.at(show, 'HoldProfileForWindow(parent, browser->GetProfile());'))

    def test_the_hold_is_a_browser_window_keep_alive_for_regular_profiles_of_a_live_window(self):
        for include in (
            '#include "ardia/linux/ac_linux_profile_holds.h"',
            '#include "chrome/browser/profiles/keep_alive/profile_keep_alive_types.h"',
            '#include "chrome/browser/profiles/keep_alive/scoped_profile_keep_alive.h"',
        ):
            self.needs(HOST, include, 'the host does not include what the hold needs')
        self.needs(HOST, 'linux_app::ProfileHolds<Profile, ScopedProfileKeepAlive> profile_holds_;',
                   'the host keeps no holds')
        hold = self.body('  bool HoldProfileForWindow(uint64_t window, Profile* profile) {')
        for condition in (
            'library_stopped_',
            'quit_committed_',
            '!attached_windows_.Contains(window)',
            'profile->IsOffTheRecord()',
            'profile->ShutdownStarted()',
            '!g_browser_process',
            'g_browser_process->IsShuttingDown()',
            'profile_holds_.Take(window, profile,',
            'ScopedProfileKeepAlive::TryAcquire(',
            'ProfileKeepAliveOrigin::kBrowserWindow',
        ):
            self.needs(hold, condition, 'the hold is not limited to a regular profile of a live window')

    def test_a_window_closing_a_profile_being_closed_and_quitting_release_the_holds(self):
        detach = self.body('  void DetachWindow(uint64_t window_handle) {')
        self.needs(detach, 'profile_holds_.ReleaseWindow(window_handle);', 'DetachWindow keeps the window\'s holds')
        self.assertLess(self.at(detach, 'profile_holds_.ReleaseWindow(window_handle);'),
                        self.at(detach, 'attached_windows_.Detach(window_handle);'))
        detach_all = self.body('  void DetachAllWindows() {')
        self.needs(detach_all, 'profile_holds_.ReleaseAll();', 'DetachAllWindows keeps holds')
        stop = self.body('  void StopLibrary() {')
        self.assertLess(self.at(stop, 'DetachAllWindows();'), self.at(stop, 'keep_alive_.reset();'))
        fail = self.body('  void FailStart(const std::string& reason) {')
        self.needs(fail, 'DetachAllWindows();', 'a failed start keeps holds')
        close = self.body('  void CloseBrowsersOfProfile(Profile* profile) {')
        self.needs(close, 'profile_holds_.ReleaseProfile(profile);', 'closing a profile\'s browsers keeps its holds')
        self.assertLess(self.at(close, 'profile_holds_.ReleaseProfile(profile);'),
                        self.at(close, 'core_.CloseBrowsersOfProfile('))

    def test_a_page_that_fails_to_open_gives_back_only_the_hold_it_took(self):
        hold = self.body('  bool HoldProfileForWindow(uint64_t window, Profile* profile) {')
        self.needs(hold, 'profile_holds_.Holds(window, profile)', 'a hold that already exists is reported as newly taken')
        self.assertLess(self.at(hold, 'profile_holds_.Holds(window, profile)'), self.at(hold, 'profile_holds_.Take(window, profile,'))
        self.needs(HOST, '    bool took_hold = false;', 'a hosted page does not remember that it took the hold')
        shows = self.body('  bool ShowsProfile(uint64_t window, const Profile* profile) const {')
        self.needs(shows, 'entry.second.parent == window', 'ShowsProfile ignores the window')
        self.needs(shows, 'entry.second.profile.get() == profile', 'ShowsProfile ignores the profile')
        close = self.body('  void CloseNewPage(Browser* browser) {')
        self.needs(close, 'const bool took_hold = found->second.took_hold;', 'CloseNewPage does not read took_hold')
        self.needs(close, 'if (took_hold && !ShowsProfile(parent, profile)) {', 'CloseNewPage releases a hold it did not take or another page needs')
        self.needs(close, 'profile_holds_.Release(parent, profile);', 'CloseNewPage keeps the hold of a page that never opened')
        self.assertLess(self.at(close, 'hosted_.erase(found);'), self.at(close, 'ShowsProfile(parent, profile)'))
        self.assertLess(self.at(close, 'profile_holds_.Release(parent, profile);'), self.at(close, 'browser->GetWindow()->Close();'))
        place = self.body('  bool PlaceTabInParent(content::WebContents* contents,')
        failed_move = self.between(place, 'if (!MoveTab(contents, from, target)) {', 'return false;')
        self.needs(failed_move, 'CloseNewPage(target);', 'a tab that could not move leaves the new page\'s hold behind')
        self.assertNotIn('hosted_.erase(target);', failed_move)
        finish = self.body('  void FinishCreateTab(std::string key,')
        self.assertLess(self.at(finish, 'if (!contents) {'), self.at(finish, 'CloseNewPage(browser);'))

    def test_the_build_compiles_the_holds_against_the_keep_alive_target(self):
        build = (LINUX / 'BUILD.gn').read_text()
        self.needs(build, '"ac_linux_profile_holds.h"', 'BUILD.gn does not list the holds header')
        self.needs(build, '"//chrome/browser/profiles/keep_alive"', 'BUILD.gn does not depend on the keep-alive target')


if __name__ == '__main__':
    unittest.main()
