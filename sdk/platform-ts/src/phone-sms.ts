/** Compact JWE (RFC 7516). Supply the public JWK obtained on the owner’s
 * Desktop. Reuse the returned request with hold_id after owner approval. */
export async function sealPhoneSms(
  publicKey: JsonWebKey,
  serial: string,
  to: string,
  text: string,
  subscription_id?: number,
) {
  if (!serial.startsWith("link:") || !/^\+?[0-9]{3,15}$/.test(to) || !text || text.length > 1000)
    throw new Error("Expected a linked phone, a phone number and 1–1000 characters.");
  const encode = (bytes: Uint8Array) =>
    btoa(String.fromCharCode(...bytes)).replace(/=+$/, "").replaceAll("+", "-").replaceAll("/", "_");
  const utf8 = new TextEncoder();
  const header = encode(utf8.encode(JSON.stringify({alg: "RSA-OAEP-256", enc: "A256GCM"})));
  const rsa = await crypto.subtle.importKey("jwk", publicKey, {name:"RSA-OAEP", hash:"SHA-256"}, false, ["wrapKey"]);
  const key = await crypto.subtle.generateKey({name:"AES-GCM", length:256}, true, ["encrypt"]);
  const wrapped = await crypto.subtle.wrapKey("raw", key, rsa, "RSA-OAEP");
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const data = utf8.encode(JSON.stringify({serial, to, text, subscription_id, issued:Date.now(), id:crypto.randomUUID()}));
  const encrypted = new Uint8Array(await crypto.subtle.encrypt(
    {name:"AES-GCM", iv, additionalData:utf8.encode(header)}, key, data,
  ));
  const sealed = [header, encode(new Uint8Array(wrapped)), encode(iv),
    encode(encrypted.slice(0,-16)), encode(encrypted.slice(-16))].join(".");
  return {name:"phone.sms.send", arguments:{sealed}};
}
