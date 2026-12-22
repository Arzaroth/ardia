#include "chrome/browser/ardia/ac_permission_prompts.h"

#include <algorithm>
#include <map>
#include <memory>
#include <optional>
#include <utility>
#include <variant>
#include <vector>

#include "base/functional/bind.h"
#include "base/location.h"
#include "base/memory/ptr_util.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/strings/string_number_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors.h"
#include "chrome/browser/file_system_access/file_system_access_permission_request_manager.h"
#include "chrome/browser/permissions/system/system_permission_settings.h"
#include "components/content_settings/core/common/content_settings_types.h"
#include "components/permissions/embedded_permission_prompt_flow_model.h"
#include "components/permissions/permission_prompt.h"
#include "components/permissions/permission_request.h"
#include "components/permissions/permission_uma_constants.h"
#include "components/permissions/permission_util.h"
#include "components/permissions/request_type.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "url/origin.h"

extern std::unique_ptr<permissions::PermissionPrompt> (
    *g_ardia_create_permission_prompt)(
    content::WebContents* web_contents,
    permissions::PermissionPrompt::Delegate* delegate,
    bool* default_handling);

extern bool (*g_ardia_file_system_restore_prompt)(
    const FileSystemAccessPermissionRequestManager::RequestData& request,
    base::OnceCallback<void(permissions::PermissionAction)>& callback,
    content::WebContents* web_contents);

namespace ardia {

namespace {

PermissionPromptHost& Host() {
  static base::NoDestructor<PermissionPromptHost> host;
  return *host;
}

void Post(base::OnceClosure task) {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
                                                              std::move(task));
}

void TellDismissed(const std::string& id) {
  if (Host().dismissed) {
    Host().dismissed.Run(id);
  }
}

bool Ask(content::WebContents* contents, base::DictValue request) {
  return contents && Host().ask && Host().ask.Run(contents, std::move(request));
}

const char* KindName(permissions::RequestType type) {
  using permissions::RequestType;
  switch (type) {
    case RequestType::kCameraStream:
      return "camera";
    case RequestType::kMicStream:
      return "microphone";
    case RequestType::kCameraPanTiltZoom:
      return "cameraPanTiltZoom";
    case RequestType::kGeolocation:
      return "location";
    case RequestType::kNotifications:
      return "notifications";
    case RequestType::kClipboard:
      return "clipboard";
    case RequestType::kMidiSysex:
      return "midi";
    case RequestType::kMultipleDownloads:
      return "multipleDownloads";
    case RequestType::kLocalFonts:
      return "localFonts";
    case RequestType::kIdleDetection:
      return "idleDetection";
    case RequestType::kStorageAccess:
      return "storageAccess";
    case RequestType::kWindowManagement:
      return "windowManagement";
    case RequestType::kFileSystemAccess:
      return "fileSystem";
    case RequestType::kKeyboardLock:
      return "keyboardLock";
    case RequestType::kPointerLock:
      return "pointerLock";
    case RequestType::kRegisterProtocolHandler:
      return "protocolHandler";
    case RequestType::kSensors:
      return "sensors";
    case RequestType::kLocalNetwork:
    case RequestType::kLoopbackNetwork:
      return "localNetwork";
    case RequestType::kVrSession:
      return "vr";
    case RequestType::kArSession:
      return "ar";
    case RequestType::kHandTracking:
      return "handTracking";
    case RequestType::kIdentityProvider:
      return "identityProvider";
    case RequestType::kWebAppInstallation:
      return "webAppInstallation";
    case RequestType::kCapturedSurfaceControl:
      return "capturedSurfaceControl";
    case RequestType::kDiskQuota:
      return "diskQuota";
    default:
      return nullptr;
  }
}

class HostedPermissionPrompt;

std::map<std::string, base::WeakPtr<HostedPermissionPrompt>>& Prompts() {
  static base::NoDestructor<
      std::map<std::string, base::WeakPtr<HostedPermissionPrompt>>>
      prompts;
  return *prompts;
}

using Variant = permissions::EmbeddedPermissionPromptFlowModel::Variant;

enum class Step { kAsk, kAlreadyAllowed, kSystemPrompt, kAcknowledge };

Step StepOf(permissions::PermissionPrompt::Delegate* delegate) {
  permissions::EmbeddedPermissionPromptFlowModel* flow =
      delegate->GetEmbeddedPromptFlowModel();
  if (!flow) {
    return Step::kAsk;
  }
  const bool later_step = delegate->WasCurrentRequestAlreadyDisplayed();
  switch (flow->prompt_variant()) {
    case Variant::kOsPrompt:
      return Step::kSystemPrompt;
    case Variant::kAsk:
    case Variant::kPreviouslyDenied:
      return later_step ? Step::kAcknowledge : Step::kAsk;
    case Variant::kPreviouslyGranted:
      return later_step ? Step::kAcknowledge : Step::kAlreadyAllowed;
    case Variant::kOsSystemSettings:
    case Variant::kAdministratorGranted:
    case Variant::kAdministratorDenied:
    case Variant::kUninitialized:
      return Step::kAcknowledge;
  }
  return Step::kAcknowledge;
}

bool AnySystemPromptLeft(const std::vector<ContentSettingsType>& types) {
  return std::ranges::any_of(types, [](ContentSettingsType type) {
    return system_permission_settings::CanPrompt(type);
  });
}

class HostedPermissionPrompt : public permissions::PermissionPrompt {
 public:
  HostedPermissionPrompt(content::WebContents* contents, Delegate* delegate)
      : contents_(contents->GetWeakPtr()),
        delegate_(delegate),
        step_(StepOf(delegate)) {
    static int last_id = 0;
    id_ = "p" + base::NumberToString(++last_id);
    Prompts()[id_] = weak_factory_.GetWeakPtr();
    switch (step_) {
      case Step::kAsk:
      case Step::kAlreadyAllowed:
        AskHost(contents);
        break;
      case Step::kSystemPrompt:
        PostToSelf(&HostedPermissionPrompt::AskSystem);
        break;
      case Step::kAcknowledge:
        PostToSelf(&HostedPermissionPrompt::Acknowledge);
        break;
    }
  }

  ~HostedPermissionPrompt() override {
    Prompts().erase(id_);
    if (asked_host_ && !answered_) {
      Post(base::BindOnce(&TellDismissed, id_));
    }
  }

  bool WaitsFor(const content::WebContents* contents) const {
    return asked_host_ && !answered_ && contents_.get() == contents;
  }

  void Resolve(const std::string& result, bool remember) {
    if (!asked_host_ || answered_) {
      return;
    }
    answered_ = true;
    Post(base::BindOnce(&HostedPermissionPrompt::Apply,
                        weak_factory_.GetWeakPtr(), result, remember));
  }

  bool UpdateAnchor() override { return true; }
  TabSwitchingBehavior GetTabSwitchingBehavior() override {
    return TabSwitchingBehavior::kKeepPromptAlive;
  }
  permissions::PermissionPromptDisposition GetPromptDisposition()
      const override {
    return permissions::PermissionPromptDisposition::CUSTOM_MODAL_DIALOG;
  }
  bool IsAskPrompt() const override { return step_ == Step::kAsk; }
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
  void AskHost(content::WebContents* contents) {
    asked_host_ = true;
    base::ListValue kinds;
    std::vector<std::string> seen;
    for (const auto& request : delegate_->Requests()) {
      const char* kind = KindName(request->request_type());
      if (kind && std::ranges::find(seen, kind) == seen.end()) {
        seen.push_back(kind);
        kinds.Append(kind);
      }
    }
    base::DictValue request;
    request.Set("id", id_);
    request.Set("origin", delegate_->GetRequestingOrigin().spec());
    request.Set("permissions", std::move(kinds));
    request.Set("temporary", step_ == Step::kAsk && AllowsOneTime());
    Post(base::BindOnce(&HostedPermissionPrompt::SendToHost,
                        weak_factory_.GetWeakPtr(), contents->GetWeakPtr(),
                        std::move(request)));
  }

  void SendToHost(base::WeakPtr<content::WebContents> contents,
                  base::DictValue request) {
    if (contents && !Ask(contents.get(), std::move(request))) {
      asked_host_ = false;
      if (Current()) {
        delegate_->Ignore(PromptOptions(std::monostate{}));
      }
    }
  }

  void PostToSelf(void (HostedPermissionPrompt::*step)()) {
    Post(base::BindOnce(step, weak_factory_.GetWeakPtr()));
  }

  bool Current() const { return delegate_->GetCurrentPrompt() == this; }

  bool AllowsOneTime() const {
    return std::ranges::all_of(delegate_->Requests(), [](const auto& asked) {
      return permissions::PermissionUtil::DoesSupportTemporaryGrants(
          asked->GetContentSettingsType());
    });
  }

  void Apply(const std::string& result, bool remember) {
    if (!Current()) {
      return;
    }
    Delegate* delegate = delegate_;
    const PromptOptions options(std::monostate{});
    const bool accept = result == "accept";
    if (result == "deny" && remember) {
      delegate->Deny(options);
    } else if (!accept || step_ == Step::kAlreadyAllowed) {
      delegate->Dismiss(options);
    } else if (remember) {
      delegate->Accept(options);
    } else if (AllowsOneTime()) {
      delegate->AcceptThisTime(options);
    } else {
      delegate->Dismiss(options);
    }
  }

  void AskSystem() {
    if (!Current()) {
      return;
    }
    std::vector<ContentSettingsType> types;
    for (const auto& request : delegate_->Requests()) {
      types.push_back(request->GetContentSettingsType());
    }
    if (!AnySystemPromptLeft(types)) {
      delegate_->AdvanceOrFinalizeEmbeddedPromptFlow();
      return;
    }
    pending_system_answers_ = types.size();
    for (ContentSettingsType type : types) {
      system_permission_settings::Request(
          type, base::BindOnce(&HostedPermissionPrompt::OnSystemAnswer,
                               weak_factory_.GetWeakPtr(), types));
    }
  }

  void OnSystemAnswer(std::vector<ContentSettingsType> types) {
    if (pending_system_answers_ == 0 || --pending_system_answers_ > 0 ||
        !Current() || AnySystemPromptLeft(types)) {
      return;
    }
    delegate_->AdvanceOrFinalizeEmbeddedPromptFlow();
  }

  void Acknowledge() {
    if (Current()) {
      delegate_->Dismiss(PromptOptions(std::monostate{}));
    }
  }

  const base::WeakPtr<content::WebContents> contents_;
  const raw_ptr<Delegate> delegate_;
  const Step step_;
  std::string id_;
  bool asked_host_ = false;
  bool answered_ = false;
  size_t pending_system_answers_ = 0;
  base::WeakPtrFactory<HostedPermissionPrompt> weak_factory_{this};
};

std::unique_ptr<permissions::PermissionPrompt> CreatePrompt(
    content::WebContents* contents,
    permissions::PermissionPrompt::Delegate* delegate,
    bool* default_handling) {
  *default_handling = false;
  if (auto agent_prompt =
          MaybeCreateAgentPermissionPrompt(contents, delegate)) {
    return agent_prompt;
  }
  if (!contents || !Host().shows || !Host().shows.Run(contents)) {
    *default_handling = true;
    return nullptr;
  }
  return std::make_unique<HostedPermissionPrompt>(contents, delegate);
}

using RestoreCallback = base::OnceCallback<void(permissions::PermissionAction)>;

class HostedFileRestorePrompt : public content::WebContentsObserver {
 public:
  static std::map<std::string, std::unique_ptr<HostedFileRestorePrompt>>&
  All() {
    static base::NoDestructor<
        std::map<std::string, std::unique_ptr<HostedFileRestorePrompt>>>
        prompts;
    return *prompts;
  }

  static void Start(content::WebContents* contents,
                    const url::Origin& origin,
                    RestoreCallback callback) {
    static int last_id = 0;
    const std::string id = "r" + base::NumberToString(++last_id);
    All()[id] = base::WrapUnique(
        new HostedFileRestorePrompt(contents, id, std::move(callback)));
    base::DictValue request;
    request.Set("id", id);
    request.Set("origin", origin.GetURL().spec());
    request.Set("permissions", base::ListValue().Append("fileSystem"));
    Post(base::BindOnce(&HostedFileRestorePrompt::SendToHost, id,
                        std::move(request)));
  }

  static bool Resolve(const std::string& id,
                      const std::string& result,
                      bool remember) {
    if (!All().contains(id)) {
      return false;
    }
    permissions::PermissionAction action =
        permissions::PermissionAction::DISMISSED;
    if (result == "accept") {
      action = permissions::PermissionAction::GRANTED_ONCE;
    } else if (result == "deny" && remember) {
      action = permissions::PermissionAction::DENIED;
    }
    Post(base::BindOnce(&HostedFileRestorePrompt::Finish, id, action, false));
    return true;
  }

  void DidFinishNavigation(content::NavigationHandle* navigation) override {
    if (navigation->IsInPrimaryMainFrame() && navigation->HasCommitted() &&
        !url::IsSameOriginWith(navigation->GetPreviousPrimaryMainFrameURL(),
                               navigation->GetURL())) {
      Dismiss();
    }
  }
  void WebContentsDestroyed() override { Dismiss(); }

 private:
  HostedFileRestorePrompt(content::WebContents* contents,
                          std::string id,
                          RestoreCallback callback)
      : content::WebContentsObserver(contents),
        id_(std::move(id)),
        callback_(std::move(callback)) {}

  static void SendToHost(const std::string& id, base::DictValue request) {
    auto it = All().find(id);
    if (it != All().end() && it->second->web_contents() &&
        !Ask(it->second->web_contents(), std::move(request))) {
      Finish(id, permissions::PermissionAction::DISMISSED, false);
    }
  }

  void Dismiss() {
    Post(base::BindOnce(&HostedFileRestorePrompt::Finish, id_,
                        permissions::PermissionAction::DISMISSED, true));
    Observe(nullptr);
  }

  static void Finish(const std::string& id,
                     permissions::PermissionAction action,
                     bool tell_host) {
    auto it = All().find(id);
    if (it == All().end()) {
      return;
    }
    RestoreCallback callback = std::move(it->second->callback_);
    All().erase(it);
    if (tell_host) {
      TellDismissed(id);
    }
    std::move(callback).Run(action);
  }

  const std::string id_;
  RestoreCallback callback_;
};

bool AskHostToRestoreFiles(
    const FileSystemAccessPermissionRequestManager::RequestData& request,
    RestoreCallback& callback,
    content::WebContents* contents) {
  if (!contents || !Host().shows || !Host().shows.Run(contents)) {
    return false;
  }
  HostedFileRestorePrompt::Start(contents, request.origin, std::move(callback));
  return true;
}

}

PermissionPromptHost::PermissionPromptHost() = default;
PermissionPromptHost::PermissionPromptHost(PermissionPromptHost&&) = default;
PermissionPromptHost& PermissionPromptHost::operator=(PermissionPromptHost&&) =
    default;
PermissionPromptHost::~PermissionPromptHost() = default;

void InstallPermissionPrompts(PermissionPromptHost host) {
  Host() = std::move(host);
  g_ardia_create_permission_prompt = &CreatePrompt;
  g_ardia_file_system_restore_prompt = &AskHostToRestoreFiles;
}

bool PermissionPromptWaits(content::WebContents* contents) {
  return contents && std::ranges::any_of(Prompts(), [&](const auto& prompt) {
           return prompt.second && prompt.second->WaitsFor(contents);
         });
}

void ResolvePermissionPrompt(const std::string& id,
                             const std::string& result,
                             bool remember) {
  if (HostedFileRestorePrompt::Resolve(id, result, remember)) {
    return;
  }
  auto it = Prompts().find(id);
  if (it != Prompts().end() && it->second) {
    it->second->Resolve(result, remember);
  }
}

}
