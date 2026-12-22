// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_save_question.h"

#include <memory>

#include "ardia/core/ac_host_visibility.h"
#include "base/supports_user_data.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "components/download/public/common/download_item.h"
#include "content/public/browser/download_item_utils.h"
#include "content/public/browser/web_contents.h"

extern void (*g_ardia_download_started)(download::DownloadItem*);
extern bool (*g_ardia_download_from_agent)(download::DownloadItem*);
extern bool (*g_ardia_window_shows_question)(BrowserWindowInterface*);

namespace ardia {

namespace {

const char kFromAgentKey[] = "ardia_download_from_agent";

void NoteStarted(download::DownloadItem* item) {
  content::WebContents* page = content::DownloadItemUtils::GetWebContents(item);
  if (page && ardiacore::InAutomationWindow(page)) {
    item->SetUserData(kFromAgentKey, std::make_unique<base::SupportsUserData::Data>());
  }
}

bool FromAgent(download::DownloadItem* item) {
  return item->GetUserData(kFromAgentKey);
}

bool ShowsQuestion(BrowserWindowInterface* window) {
  content::WebContents* page = window->GetTabStripModel()->GetActiveWebContents();
  return page && !ardiacore::IsAutomationWindow(window) &&
         ardiacore::ShownByHost(page) != false;
}

}

void InstallSaveQuestion() {
  g_ardia_download_started = &NoteStarted;
  g_ardia_download_from_agent = &FromAgent;
  g_ardia_window_shows_question = &ShowsQuestion;
}

}
