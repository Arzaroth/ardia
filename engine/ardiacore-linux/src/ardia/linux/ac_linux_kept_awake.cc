#include "ardia/linux/ac_linux_kept_awake.h"

#include <optional>

#include "base/functional/function_ref.h"
#include "base/memory/weak_ptr.h"
#include "chrome/browser/ardia/ac_cli_visible_tabs.h"
#include "components/download/public/common/download_item.h"
#include "components/performance_manager/public/graph/frame_node.h"
#include "components/performance_manager/public/graph/page_node.h"
#include "components/performance_manager/public/performance_manager.h"
#include "content/public/browser/ardia_live_connection.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/download_item_utils.h"
#include "content/public/browser/download_manager.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore {

namespace {

using performance_manager::FrameNode;
using performance_manager::PerformanceManager;

bool RunsDownload(content::WebContents* contents) {
  content::DownloadManager* manager =
      contents->GetBrowserContext()->GetDownloadManager();
  if (!manager) {
    return false;
  }
  content::DownloadManager::DownloadVector items;
  manager->GetAllDownloads(&items);
  for (download::DownloadItem* item : items) {
    if (item->GetState() == download::DownloadItem::IN_PROGRESS &&
        content::DownloadItemUtils::GetOriginalWebContents(item) == contents) {
      return true;
    }
  }
  return false;
}

bool HasLiveConnection(content::WebContents* contents) {
  bool live = false;
  contents->GetPrimaryMainFrame()->ForEachRenderFrameHost(
      [&live](content::RenderFrameHost* frame) {
        live = live || content::ArdiaFrameHasLiveConnection(frame);
      });
  return live;
}

void VisitFrames(const FrameNode* frame,
                 base::FunctionRef<void(const FrameNode*)> visit) {
  visit(frame);
  for (const FrameNode* child : frame->GetChildFrameNodes()) {
    VisitFrames(child, visit);
  }
}

struct PageUse {
  bool used = false;
  bool web_lock = false;
  bool indexed_db_lock = false;
};

std::optional<PageUse> PageUseOf(content::WebContents* contents) {
  if (!PerformanceManager::IsAvailable()) {
    return std::nullopt;
  }
  auto page = PerformanceManager::GetPrimaryPageNodeForWebContents(contents);
  if (!page) {
    return std::nullopt;
  }
  PageUse use;
  for (const FrameNode* main : page->GetMainFrameNodes()) {
    VisitFrames(main, [&use](const FrameNode* frame) {
      use.used = use.used || frame->HadUserActivation();
      use.web_lock = use.web_lock || frame->IsHoldingWebLock();
      use.indexed_db_lock =
          use.indexed_db_lock || frame->IsHoldingBlockingIndexedDBLock();
    });
  }
  return use;
}

}

LinuxTabKeptAwake LinuxTabKeptAwakeNow(content::WebContents* contents) {
  if (!contents || contents->WasDiscarded()) {
    return {};
  }
  const content::NavigationEntry* entry =
      contents->GetController().GetLastCommittedEntry();
  const std::optional<PageUse> use = PageUseOf(contents);
  return {
      .posted_document = entry && entry->GetHasPostData(),
      .before_unload =
          contents->NeedToFireBeforeUnload() && (!use || use->used),
      .download = RunsDownload(contents),
      .cli_session = ardia::HasOwnVisibleCapture(contents),
      .live_connection = HasLiveConnection(contents),
      .web_lock = use && use->web_lock,
      .indexed_db_lock = use && use->indexed_db_lock,
  };
}

std::vector<int> LinuxTabKeptAwakeCodesNow(content::WebContents* contents) {
  return LinuxKeptAwakeCodes(LinuxTabKeptAwakeNow(contents));
}

}
