#include "ardia/linux/ac_linux_kept_awake.h"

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

void NoteLocks(content::WebContents* contents, LinuxTabKeptAwake& kept_awake) {
  if (!PerformanceManager::IsAvailable()) {
    return;
  }
  auto page = PerformanceManager::GetPrimaryPageNodeForWebContents(contents);
  if (!page) {
    return;
  }
  for (const FrameNode* main : page->GetMainFrameNodes()) {
    VisitFrames(main, [&kept_awake](const FrameNode* frame) {
      kept_awake.web_lock = kept_awake.web_lock || frame->IsHoldingWebLock();
      kept_awake.indexed_db_lock = kept_awake.indexed_db_lock ||
                                   frame->IsHoldingBlockingIndexedDBLock();
    });
  }
}

}

LinuxTabKeptAwake LinuxTabKeptAwakeNow(content::WebContents* contents) {
  if (!contents || contents->WasDiscarded()) {
    return {};
  }
  const content::NavigationEntry* entry =
      contents->GetController().GetLastCommittedEntry();
  LinuxTabKeptAwake kept_awake{
      .posted_document = entry && entry->GetHasPostData(),
      .before_unload = contents->NeedToFireBeforeUnload(),
      .download = RunsDownload(contents),
      .cli_session = ardia::HasOwnVisibleCapture(contents),
      .live_connection = HasLiveConnection(contents),
  };
  NoteLocks(contents, kept_awake);
  return kept_awake;
}

std::vector<int> LinuxTabKeptAwakeCodesNow(content::WebContents* contents) {
  return LinuxKeptAwakeCodes(LinuxTabKeptAwakeNow(contents));
}

}
