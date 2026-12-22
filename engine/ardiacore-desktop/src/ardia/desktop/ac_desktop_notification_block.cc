#include "ardia/desktop/ac_desktop_notification_block.h"

#include <optional>
#include <variant>
#include <vector>

#include "base/functional/bind.h"
#include "base/location.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/task/sequenced_task_runner.h"
#include "components/permissions/permission_request.h"
#include "components/permissions/permission_uma_constants.h"
#include "components/permissions/request_type.h"
#include "ui/gfx/geometry/rect.h"

namespace ardia::desktop {

namespace {

bool g_block_notification_requests = false;

bool AsksOnlyForNotifications(
    permissions::PermissionPrompt::Delegate* delegate) {
  const auto& requests = delegate->Requests();
  for (const auto& request : requests) {
    if (request->request_type() != permissions::RequestType::kNotifications) {
      return false;
    }
  }
  return !requests.empty();
}

class DeniedNotificationPrompt : public permissions::PermissionPrompt {
 public:
  explicit DeniedNotificationPrompt(Delegate* delegate) : delegate_(delegate) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&DeniedNotificationPrompt::Deny,
                                  weak_factory_.GetWeakPtr()));
  }

  ~DeniedNotificationPrompt() override = default;

  bool UpdateAnchor() override { return true; }
  TabSwitchingBehavior GetTabSwitchingBehavior() override {
    return TabSwitchingBehavior::kKeepPromptAlive;
  }
  permissions::PermissionPromptDisposition GetPromptDisposition()
      const override {
    return permissions::PermissionPromptDisposition::CUSTOM_MODAL_DIALOG;
  }
  bool IsAskPrompt() const override { return true; }
  std::optional<gfx::Rect> GetViewBoundsInScreen() const override {
    return std::nullopt;
  }
  std::vector<permissions::ElementAnchoredBubbleVariant> GetPromptVariants()
      const override {
    return {};
  }
  std::optional<permissions::feature_params::PermissionElementPromptPosition>
  GetPromptPosition() const override {
    return std::nullopt;
  }

 private:
  void Deny() {
    if (delegate_->GetCurrentPrompt() == this) {
      delegate_->Deny(PromptOptions(std::monostate{}));
    }
  }

  const raw_ptr<Delegate> delegate_;
  base::WeakPtrFactory<DeniedNotificationPrompt> weak_factory_{this};
};

}

void SetDesktopBlockNotificationRequests(bool enabled) {
  g_block_notification_requests = enabled;
}

std::unique_ptr<permissions::PermissionPrompt> MaybeBlockNotificationRequest(
    permissions::PermissionPrompt::Delegate* delegate) {
  if (!g_block_notification_requests || !delegate ||
      !AsksOnlyForNotifications(delegate)) {
    return nullptr;
  }
  return std::make_unique<DeniedNotificationPrompt>(delegate);
}

}
