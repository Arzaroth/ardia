// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_save_question.h"

#include "ardia/core/ac_host_visibility.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"

extern bool (*g_ardia_window_shows_question)(BrowserWindowInterface*);

namespace ardia {

namespace {

bool ShowsQuestion(BrowserWindowInterface* window) {
  content::WebContents* page = window->GetTabStripModel()->GetActiveWebContents();
  return page && !ardiacore::IsAutomationWindow(window) &&
         ardiacore::ShownByHost(page) != false;
}

}

void InstallSaveQuestionWindows() {
  g_ardia_window_shows_question = &ShowsQuestion;
}

}
