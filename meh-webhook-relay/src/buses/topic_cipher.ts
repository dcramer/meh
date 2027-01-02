import { createCipheriv, createDecipheriv, createHmac, randomBytes } from "node:crypto";

const ALGORITHM = "aes-256-gcm";
const NONCE_BYTES = 12;
const TAG_BYTES = 16;

export class TopicCipher {
  readonly #secret: string;

  constructor(secret: string) {
    this.#secret = secret;
  }

  nameOf(topic: string): string {
    return this.#derive("name", topic).toString("base64url");
  }

  seal(topic: string, text: string): Buffer {
    const nonce = randomBytes(NONCE_BYTES);
    const cipher = createCipheriv(ALGORITHM, this.#derive("encryption", topic), nonce, { authTagLength: TAG_BYTES });
    return Buffer.concat([nonce, cipher.update(text, "utf8"), cipher.final(), cipher.getAuthTag()]);
  }

  open(topic: string, sealed: Uint8Array): string {
    const bytes = Buffer.from(sealed);
    if (bytes.length < NONCE_BYTES + TAG_BYTES) throw new Error("The message is too short");
    const decipher = createDecipheriv(ALGORITHM, this.#derive("encryption", topic), bytes.subarray(0, NONCE_BYTES), { authTagLength: TAG_BYTES });
    decipher.setAuthTag(bytes.subarray(-TAG_BYTES));
    return Buffer.concat([decipher.update(bytes.subarray(NONCE_BYTES, -TAG_BYTES)), decipher.final()]).toString("utf8");
  }

  #derive(purpose: string, topic: string): Buffer {
    return createHmac("sha256", this.#secret).update(`${purpose}:${topic}`).digest();
  }
}
