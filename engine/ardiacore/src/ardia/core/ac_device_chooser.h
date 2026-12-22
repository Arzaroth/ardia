#ifndef ARDIA_CORE_AC_DEVICE_CHOOSER_H_
#define ARDIA_CORE_AC_DEVICE_CHOOSER_H_

#import <Foundation/Foundation.h>

namespace content {
class WebContents;
}

namespace ardiacore {

void InstallDeviceChoosers();
void SelectDevice(int chooser_id, int index);
void CancelDeviceChooser(int chooser_id);
void RefreshDeviceChooser(int chooser_id);
void OpenDeviceChooserSettings(int chooser_id);
NSArray<NSDictionary*>* TestChooserEvents();

void HostDeviceChooser(content::WebContents* contents, NSDictionary* state);

}

#endif
