import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const patch = readFileSync(new URL("../../../engine/patches/chromium-settings-answer-only-open-pages.patch", import.meta.url), "utf8");
const after = patch.slice(patch.indexOf("\n--- a/")).split("\n").filter((line) => /^[ +](?!\+\+ )/.test(line)).map((line) => line.slice(1)).join("\n");
const stop = String.raw`\s*if \(!autofill_client\(\)\) \{\s*Respond\(Error\(kErrorAutofillClientUnavailable\)\);\s*return;\s*\}`;

function check(source) {
  assert.match(source, /content::WebContents\* sender = GetSenderWebContents\(\);\s*return sender \? autofill::ContentAutofillClient::FromWebContents\(sender\)\s*: nullptr;/, "no client for a page that is gone");
  for (const answer of [
    String.raw`GetLocalCardFunction::OnReauthFinished\(bool can_retrieve\) \{`,
    String.raw`const autofill::EntityInstance& entity_instance,\s*bool auth_succeeded\) \{`,
    String.raw`ToggleAutofillAiReauthRequirementFunction::\s*OnReauthCompleted\(bool auth_succeeded\) \{`,
  ]) {
    assert.match(source, new RegExp(answer + stop), `${answer} stops before it uses the page`);
  }
  assert.match(source, /PasswordManagerUI::~PasswordManagerUI\(\) \{\s*if \(passwords_private_delegate_\) \{\s*passwords_private_delegate_->CancelAuthentication\(\);/, "a closing password page cancels its prompt");
  assert.match(source, /PasswordsPrivateDelegateImpl::CancelAuthentication\(\) \{\s*if \(device_authenticator_\) \{\s*device_authenticator_->Cancel\(\);/);
}

test("an answer for a Settings page that closed during the prompt does nothing", () => {
  check(after);
  const guards = [...after.matchAll(/  if \(!autofill_client\(\)\) \{\n[^}]+\}\n/g)];
  assert.equal(guards.length, 3);
  for (const { index, 0: guard } of guards) {
    assert.throws(() => check(after.slice(0, index) + after.slice(index + guard.length)), assert.AssertionError);
  }
  assert.throws(() => check(after.replace("passwords_private_delegate_->CancelAuthentication();", "")), assert.AssertionError);
  assert.throws(() => check(after.replace("return sender ? ", "return ")), assert.AssertionError);
});
