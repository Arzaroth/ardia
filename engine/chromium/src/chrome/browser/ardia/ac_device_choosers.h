#ifndef CHROME_BROWSER_ARDIA_AC_DEVICE_CHOOSERS_H_
#define CHROME_BROWSER_ARDIA_AC_DEVICE_CHOOSERS_H_

#include <string_view>

#include "base/functional/callback.h"
#include "base/values.h"

namespace content {
class WebContents;
}

namespace ardia {

struct DeviceChooserHost {
  DeviceChooserHost();
  DeviceChooserHost(DeviceChooserHost&&);
  DeviceChooserHost& operator=(DeviceChooserHost&&);
  ~DeviceChooserHost();

  base::RepeatingCallback<bool(content::WebContents*)> shows;
  base::RepeatingCallback<void(content::WebContents*, base::DictValue)> tell;
  base::RepeatingCallback<bool()> opens_settings_itself;
  bool offers_help = false;
};

void InstallDeviceChoosers(DeviceChooserHost host);

void SelectDevice(int chooser_id, int option_id);

bool DevicePromptWaits(content::WebContents* contents);

void ActOnDeviceChooser(int chooser_id, std::string_view action);

}

#endif
