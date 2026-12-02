// WebAuthn for the HAL console. webauthn-rs sends binary fields as
// base64url strings; the browser API wants ArrayBuffers, and back again.
const b64u = {
  dec: (s) => Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(s.length / 4) * 4, "=")), c => c.charCodeAt(0)).buffer,
  enc: (b) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""),
};
async function post(url, body, csrf) {
  const h = {"content-type": "application/json"};
  if (csrf) h["x-csrf-token"] = csrf;
  const r = await fetch(url, {method: "POST", headers: h, body: JSON.stringify(body), credentials: "same-origin"});
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || ("request failed: " + r.status));
  return j;
}
async function halRegisterPasskey(csrf, name) {
  const s = await post("/console/passkeys/register/start", {}, csrf);
  const pk = s.options.publicKey;
  pk.challenge = b64u.dec(pk.challenge);
  pk.user.id = b64u.dec(pk.user.id);
  (pk.excludeCredentials || []).forEach(c => c.id = b64u.dec(c.id));
  const cred = await navigator.credentials.create({publicKey: pk});
  await post("/console/passkeys/register/finish", {challenge_id: s.challenge_id, name, credential: {
    id: cred.id, rawId: b64u.enc(cred.rawId), type: cred.type, extensions: cred.getClientExtensionResults(),
    response: {attestationObject: b64u.enc(cred.response.attestationObject), clientDataJSON: b64u.enc(cred.response.clientDataJSON)},
  }}, csrf);
}
async function halPasskeyLogin(email) {
  const s = await post("/console/passkey/login/start", {email});
  const pk = s.options.publicKey;
  pk.challenge = b64u.dec(pk.challenge);
  (pk.allowCredentials || []).forEach(c => c.id = b64u.dec(c.id));
  const cred = await navigator.credentials.get({publicKey: pk});
  const r = cred.response;
  const done = await post("/console/passkey/login/finish", {challenge_id: s.challenge_id, credential: {
    id: cred.id, rawId: b64u.enc(cred.rawId), type: cred.type, extensions: cred.getClientExtensionResults(),
    response: {authenticatorData: b64u.enc(r.authenticatorData), clientDataJSON: b64u.enc(r.clientDataJSON),
               signature: b64u.enc(r.signature), userHandle: r.userHandle ? b64u.enc(r.userHandle) : null},
  }});
  location.href = done.redirect;
}
