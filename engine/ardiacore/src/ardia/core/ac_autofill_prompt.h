#ifndef ARDIA_CORE_AC_AUTOFILL_PROMPT_H_
#define ARDIA_CORE_AC_AUTOFILL_PROMPT_H_

#import <Foundation/Foundation.h>

namespace content {
class WebContents;
}

namespace ardiacore {

void InstallAutofillPrompts();

NSDictionary<NSString*, id>* AutofillPrompt(content::WebContents* contents);

void ResolveAutofillPrompt(content::WebContents* contents,
                           NSInteger prompt_id,
                           NSString* action);

}

#endif
