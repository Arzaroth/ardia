#ifndef ARDIA_DESKTOP_AC_DESKTOP_NOTIFICATION_BLOCK_H_
#define ARDIA_DESKTOP_AC_DESKTOP_NOTIFICATION_BLOCK_H_

#include <memory>

#include "components/permissions/permission_prompt.h"

namespace ardia::desktop {

void SetDesktopBlockNotificationRequests(bool enabled);

std::unique_ptr<permissions::PermissionPrompt> MaybeBlockNotificationRequest(
    permissions::PermissionPrompt::Delegate* delegate);

}

#endif
