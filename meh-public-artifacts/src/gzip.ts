import { createGunzip } from "node:zlib";

export const MAX_COMPRESSED_BYTES = 3_500_000;
export const MAX_UNCOMPRESSED_BYTES = 8 * 1024 * 1024;

export interface ValidatedBundle {
  compressed: Uint8Array;
  uncompressedBytes: number;
}

export async function validateGzippedHtml(raw: Uint8Array): Promise<ValidatedBundle> {
  if (raw.byteLength === 0) {
    throw new ValidationError("Request body is empty", 400);
  }
  if (raw.byteLength > MAX_COMPRESSED_BYTES) {
    throw new ValidationError(
      `Compressed artifact exceeds the ${MAX_COMPRESSED_BYTES}-byte limit`,
      413,
    );
  }
  if (raw.byteLength < 10 || raw[0] !== 0x1f || raw[1] !== 0x8b) {
    throw new ValidationError("Body must be a gzip-compressed HTML bundle", 400);
  }

  const { totalBytes, headSample } = await boundedGunzip(raw, MAX_UNCOMPRESSED_BYTES);
  if (totalBytes === 0) {
    throw new ValidationError("Decompressed artifact is empty", 400);
  }

  const trimmed = headSample.trimStart().toLowerCase();
  const looksLikeHtml =
    trimmed.startsWith("<!doctype html") ||
    trimmed.startsWith("<html") ||
    trimmed.startsWith("<head") ||
    trimmed.startsWith("<meta") ||
    trimmed.startsWith("<style") ||
    trimmed.startsWith("<script") ||
    trimmed.startsWith("<!--");
  if (!looksLikeHtml) {
    throw new ValidationError("Bundle does not look like an HTML artifact", 400);
  }

  return {
    compressed: raw,
    uncompressedBytes: totalBytes,
  };
}

function boundedGunzip(
  compressed: Uint8Array,
  maxBytes: number,
): Promise<{ totalBytes: number; headSample: string }> {
  return new Promise((resolve, reject) => {
    const gunzip = createGunzip({ maxOutputLength: maxBytes });
    let totalBytes = 0;
    const sampleChunks: Buffer[] = [];
    let sampleLen = 0;
    let settled = false;

    const fail = (err: ValidationError) => {
      if (settled) return;
      settled = true;
      gunzip.destroy();
      reject(err);
    };

    gunzip.on("data", (chunk: Buffer) => {
      totalBytes += chunk.byteLength;
      if (totalBytes > maxBytes) {
        fail(
          new ValidationError(
            `Decompressed artifact exceeds the ${maxBytes}-byte limit`,
            413,
          ),
        );
        return;
      }
      if (sampleLen < 512) {
        const need = 512 - sampleLen;
        sampleChunks.push(chunk.subarray(0, need));
        sampleLen += Math.min(chunk.byteLength, need);
      }
    });

    gunzip.on("error", (err: NodeJS.ErrnoException) => {
      if (err.code === "ERR_BUFFER_TOO_LARGE" || err.code === "ERR_OUT_OF_RANGE") {
        fail(
          new ValidationError(
            `Decompressed artifact exceeds the ${maxBytes}-byte limit`,
            413,
          ),
        );
      } else {
        fail(new ValidationError("Invalid gzip payload", 400));
      }
    });

    gunzip.on("end", () => {
      if (settled) return;
      settled = true;
      resolve({
        totalBytes,
        headSample: Buffer.concat(sampleChunks).toString("utf8"),
      });
    });

    gunzip.end(Buffer.from(compressed));
  });
}

export class ValidationError extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.status = status;
  }
}
