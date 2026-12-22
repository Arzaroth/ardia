#include "chrome/browser/ardia/ac_device_choosers.h"

#include <algorithm>
#include <map>
#include <memory>
#include <utility>
#include <vector>

#include "ardia/core/ac_hooks.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "components/permissions/chooser_controller.h"
#include "components/strings/grit/components_strings.h"
#include "content/public/browser/web_contents.h"
#include "ui/base/l10n/l10n_util.h"

namespace ardia {

namespace {

using Controller = permissions::ChooserController;

DeviceChooserHost& Host() {
  static base::NoDestructor<DeviceChooserHost> host;
  return *host;
}

void Post(base::OnceClosure task) {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(FROM_HERE,
                                                              std::move(task));
}

class HostedDeviceChooser;

std::map<int, std::unique_ptr<HostedDeviceChooser>>& Live() {
  static base::NoDestructor<std::map<int, std::unique_ptr<HostedDeviceChooser>>>
      live;
  return *live;
}

class HostedDeviceChooser : public Controller::View {
 public:
  HostedDeviceChooser(std::unique_ptr<Controller> controller,
                      content::WebContents* contents,
                      base::ScopedClosureRunner fullscreen_blocker)
      : controller_(std::move(controller)),
        contents_(contents->GetWeakPtr()),
        fullscreen_blocker_(std::move(fullscreen_blocker)) {
    static int last_id = 0;
    id_ = ++last_id;
    controller_->set_view(this);
    Post(base::BindOnce(&HostedDeviceChooser::Announce,
                        weak_factory_.GetWeakPtr()));
  }

  ~HostedDeviceChooser() override {
    if (controller_) {
      controller_->set_view(nullptr);
    }
  }

  int id() const { return id_; }
  base::WeakPtr<HostedDeviceChooser> GetWeakPtr() {
    return weak_factory_.GetWeakPtr();
  }

  void Select(int option_id) {
    if (!open_) {
      return;
    }
    MatchOptionIds();
    std::vector<size_t> indices;
    if (const auto found = std::ranges::find(option_ids_, option_id);
        found != option_ids_.end()) {
      indices.push_back(static_cast<size_t>(found - option_ids_.begin()));
    } else if (!controller_->BothButtonsAlwaysEnabled()) {
      return;
    }
    std::unique_ptr<Controller> controller = Finish();
    controller->Select(indices);
    Release(std::move(controller));
  }

  void Cancel() {
    if (open_) {
      std::unique_ptr<Controller> controller = Finish();
      controller->Cancel();
      Release(std::move(controller));
    }
  }

  void Refresh() {
    if (open_) {
      controller_->RefreshOptions();
    }
  }

  bool WaitsFor(const content::WebContents* contents) const {
    return open_ && contents_.get() == contents;
  }

  bool OffersHelp() const {
    return Host().offers_help && open_ && controller_->ShouldShowHelpButton();
  }

  void OpenHelp() {
    if (OffersHelp()) {
      controller_->OpenHelpCenterUrl();
    }
  }

  void OpenSettings() {
    if (!open_ || !controller_->ShouldShowAdapterUnauthorizedView() ||
        (Host().opens_settings_itself && Host().opens_settings_itself.Run())) {
      return;
    }
    controller_->OpenPermissionPreferences();
  }

  void CloseFromChrome() {
    if (open_) {
      Release(Finish());
    }
  }

  void OnOptionsInitialized() override {
    option_ids_.clear();
    Changed();
  }
  void OnOptionAdded(size_t index) override {
    if (index <= option_ids_.size()) {
      option_ids_.insert(option_ids_.begin() + index, ++last_option_id_);
    }
    Changed();
  }
  void OnOptionRemoved(size_t index) override {
    if (index < option_ids_.size()) {
      option_ids_.erase(option_ids_.begin() + index);
    }
    Changed();
  }
  void OnOptionUpdated(size_t index) override { Changed(); }
  void OnAdapterEnabledChanged(bool enabled) override {
    adapter_on_ = enabled;
    Changed();
  }
  void OnAdapterAuthorizationChanged(bool authorized) override {
    authorized_ = authorized;
    Changed();
  }
  void OnRefreshStateChanged(bool refreshing) override {
    refreshing_ = refreshing;
    Changed();
  }

 private:
  void Announce() {
    announced_ = true;
    Changed();
  }

  void MatchOptionIds() {
    const size_t count = open_ ? controller_->NumOptions() : 0;
    if (option_ids_.size() == count) {
      return;
    }
    option_ids_.clear();
    while (option_ids_.size() < count) {
      option_ids_.push_back(++last_option_id_);
    }
  }

  void Changed() {
    MatchOptionIds();
    if (announced_ && contents_ && Host().tell) {
      Host().tell.Run(contents_.get(), State());
    }
  }

  base::DictValue State() const {
    base::DictValue state;
    state.Set("id", id_);
    state.Set("open", open_);
    base::ListValue options;
    if (open_) {
      Controller* c = controller_.get();
      const bool signal = c->ShouldShowIconBeforeText();
      state.Set("title", base::UTF16ToUTF8(c->GetTitle()));
      state.Set("okLabel", base::UTF16ToUTF8(c->GetOkButtonLabel()));
      state.Set("cancelLabel", base::UTF16ToUTF8(c->GetCancelButtonLabel()));
      state.Set("noOptionsText", base::UTF16ToUTF8(c->GetNoOptionsText()));
      state.Set("scanningText",
                base::UTF16ToUTF8(c->GetThrobberLabelAndTooltip().first));
      state.Set("refreshing", refreshing_);
      state.Set("canRefresh", c->ShouldShowReScanButton());
      state.Set("adapterOff", c->ShouldShowAdapterOffView() && !adapter_on_);
      state.Set("unauthorized",
                c->ShouldShowAdapterUnauthorizedView() && !authorized_);
      state.Set("bothButtonsEnabled", c->BothButtonsAlwaysEnabled());
      state.Set("showSignal", signal);
      if (OffersHelp()) {
        state.Set("helpLabel", l10n_util::GetStringUTF8(IDS_LEARN_MORE));
      }
      for (size_t i = 0; i < c->NumOptions(); ++i) {
        base::DictValue option;
        option.Set("id", base::NumberToString(option_ids_[i]));
        option.Set("name", base::UTF16ToUTF8(c->GetOption(i)));
        option.Set("connected", c->IsConnected(i));
        option.Set("paired", c->IsPaired(i));
        option.Set("signal", signal ? c->GetSignalStrengthLevel(i) : -1);
        options.Append(std::move(option));
      }
    }
    state.Set("options", std::move(options));
    return state;
  }

  std::unique_ptr<Controller> Finish() {
    open_ = false;
    Changed();
    controller_->set_view(nullptr);
    Post(base::BindOnce([](int id) { Live().erase(id); }, id_));
    return std::move(controller_);
  }

  static void Release(std::unique_ptr<Controller> controller) {
    Post(base::BindOnce([](std::unique_ptr<Controller>) {},
                        std::move(controller)));
  }

  std::unique_ptr<Controller> controller_;
  const base::WeakPtr<content::WebContents> contents_;
  base::ScopedClosureRunner fullscreen_blocker_;
  int id_ = 0;
  std::vector<int> option_ids_;
  int last_option_id_ = 0;
  bool open_ = true;
  bool announced_ = false;
  bool refreshing_ = false;
  bool adapter_on_ = true;
  bool authorized_ = true;
  base::WeakPtrFactory<HostedDeviceChooser> weak_factory_{this};
};

bool HandleDeviceChooser(content::WebContents* contents,
                         std::unique_ptr<Controller>* controller,
                         base::ScopedClosureRunner* fullscreen_blocker,
                         base::OnceClosure* close_closure) {
  if (!contents || !Host().shows || !Host().shows.Run(contents) ||
      !controller || !*controller || !fullscreen_blocker || !close_closure) {
    return false;
  }
  auto chooser = std::make_unique<HostedDeviceChooser>(
      std::move(*controller), contents, std::move(*fullscreen_blocker));
  *close_closure = base::BindOnce(&HostedDeviceChooser::CloseFromChrome,
                                  chooser->GetWeakPtr());
  const int id = chooser->id();
  Live()[id] = std::move(chooser);
  return true;
}

HostedDeviceChooser* Find(int id) {
  auto it = Live().find(id);
  return it == Live().end() ? nullptr : it->second.get();
}

}

DeviceChooserHost::DeviceChooserHost() = default;
DeviceChooserHost::DeviceChooserHost(DeviceChooserHost&&) = default;
DeviceChooserHost& DeviceChooserHost::operator=(DeviceChooserHost&&) = default;
DeviceChooserHost::~DeviceChooserHost() = default;

void InstallDeviceChoosers(DeviceChooserHost host) {
  Host() = std::move(host);
  g_ardia_device_chooser = &HandleDeviceChooser;
}

void SelectDevice(int chooser_id, int option_id) {
  if (HostedDeviceChooser* chooser = Find(chooser_id)) {
    chooser->Select(option_id);
  }
}

bool DevicePromptWaits(content::WebContents* contents) {
  return contents && std::ranges::any_of(Live(), [&](const auto& chooser) {
           return chooser.second->WaitsFor(contents);
         });
}

void ActOnDeviceChooser(int chooser_id, std::string_view action) {
  HostedDeviceChooser* chooser = Find(chooser_id);
  if (!chooser) {
    return;
  }
  if (action == "cancel") {
    chooser->Cancel();
  } else if (action == "refresh") {
    chooser->Refresh();
  } else if (action == "settings") {
    chooser->OpenSettings();
  } else if (action == "help") {
    chooser->OpenHelp();
  }
}

}
