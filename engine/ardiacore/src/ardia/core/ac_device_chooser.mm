#include "ardia/core/ac_device_chooser.h"

#include <utility>

#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_external_apps.h"
#include "ardia/core/ac_tab_info.h"
#include "base/functional/bind.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_device_choosers.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore {

void InstallDeviceChoosers() {
  ardia::DeviceChooserHost host;
  host.shows = base::BindRepeating([](content::WebContents* contents) {
    return WindowHost::ForContents(contents) != nullptr;
  });
  host.tell = base::BindRepeating(
      [](content::WebContents* contents, base::DictValue state) {
        HostDeviceChooser(contents, DictionaryFromValue(std::move(state)));
      });
  host.opens_settings_itself = base::BindRepeating([] {
    if (!TestNoLaunch()) {
      return false;
    }
    RecordTestLaunch(@{
      @"url" : @"x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?"
               @"Privacy_Bluetooth",
      @"settings" : @"bluetooth",
    });
    return true;
  });
  ardia::InstallDeviceChoosers(std::move(host));
}

NSArray<NSDictionary*>* TestChooserEvents() {
  return @[];
}

void SelectDevice(int chooser_id, int index) {
  ardia::SelectDevice(chooser_id, index);
}

void CancelDeviceChooser(int chooser_id) {
  ardia::ActOnDeviceChooser(chooser_id, "cancel");
}

void RefreshDeviceChooser(int chooser_id) {
  ardia::ActOnDeviceChooser(chooser_id, "refresh");
}

void OpenDeviceChooserSettings(int chooser_id) {
  ardia::ActOnDeviceChooser(chooser_id, "settings");
}

}
