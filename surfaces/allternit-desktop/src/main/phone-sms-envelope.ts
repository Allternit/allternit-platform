import { constants, createDecipheriv, generateKeyPair, privateDecrypt } from 'node:crypto';
import { promisify } from 'node:util';

// Keys expire with Desktop. Never export a private key or fall back to plaintext.
const generate = promisify(generateKeyPair);
function makePair() {
  return generate('rsa', { modulusLength: 3072 });
}
export class PhoneSmsEnvelope {
  private pair?: ReturnType<typeof makePair>;

  async publicKey() {
    this.pair ??= makePair();
    return (await this.pair).publicKey.export({ format: 'jwk' });
  }

  async open(serial: string, sealed: string) {
    if (!this.pair || sealed.length > 16384) throw Error('Unavailable key');
    const fields = sealed.split('.');
    if (fields.length !== 5 || !fields.every(f => /^[A-Za-z0-9_-]+$/.test(f))) throw Error('Invalid JWE');
    const [header, wrapped, iv, ciphertext, tag] = fields.map(f => Buffer.from(f, 'base64url'));
    if (header.toString() !== '{"alg":"RSA-OAEP-256","enc":"A256GCM"}' || iv.length !== 12 || tag.length !== 16)
      throw Error('Invalid JWE parameters');
    const key = privateDecrypt({
      key: (await this.pair).privateKey, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash: 'sha256',
    }, wrapped);
    const decipher = createDecipheriv('aes-256-gcm', key, iv);
    decipher.setAAD(Buffer.from(fields[0]));
    decipher.setAuthTag(tag);
    const data = JSON.parse(Buffer.concat([decipher.update(ciphertext), decipher.final()]).toString('utf8'));
    if (data.serial !== serial || typeof data.to !== 'string' || typeof data.text !== 'string' ||
        !Number.isSafeInteger(data.issued) || Math.abs(Date.now() - data.issued) > 15 * 60_000 ||
        typeof data.id !== 'string' || !/^[a-f0-9-]{36}$/.test(data.id)) throw Error('Invalid SMS');
    return {to:data.to as string, text:data.text as string, subscription_id:data.subscription_id, smsRequestId:data.id as string};
  }
}
