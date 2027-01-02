const LARGEST_BACKLOG = 8 * 1024 * 1024;

export class ConnectionCutError extends Error {}

export class ConnectionStream {
  readonly readable: ReadableStream<Uint8Array>;
  readonly ended: Promise<void>;
  readonly #cleanUp: () => Promise<void>;
  readonly #hasEnded: () => void;
  readonly #timers: NodeJS.Timeout[] = [];
  readonly #encoder = new TextEncoder();
  #controller!: ReadableStreamDefaultController<Uint8Array>;
  #beforeStart: Uint8Array[] | undefined = [];
  #beforeStartBytes = 0;
  #ending: Promise<void> | undefined;
  #isCut = false;
  #writtenSinceCheck = 0;
  #backlogAtCheck = 0;

  constructor(cleanUp: () => Promise<void>) {
    this.#cleanUp = cleanUp;
    const { promise, resolve } = Promise.withResolvers<void>();
    this.ended = promise;
    this.#hasEnded = resolve;
    this.readable = new ReadableStream<Uint8Array>(
      {
        start: (controller) => {
          this.#controller = controller;
        },
        cancel: () => {
          this.#isCut = true;
          return this.end();
        },
      },
      new ByteLengthQueuingStrategy({ highWaterMark: LARGEST_BACKLOG }),
    );
  }

  get isStarted(): boolean {
    return this.#beforeStart === undefined;
  }

  get isCut(): boolean {
    return this.#isCut;
  }

  every(intervalMs: number, work: () => void): void {
    if (!this.#ending) this.#timers.push(setInterval(work, intervalMs));
  }

  after(delayMs: number, work: () => void): void {
    if (!this.#ending) this.#timers.push(setTimeout(work, Math.max(0, delayMs)));
  }

  start(firstLine: string): void {
    const waiting = this.#beforeStart ?? [];
    this.#beforeStart = undefined;
    for (const chunk of [this.#encoder.encode(firstLine), ...waiting]) this.#enqueue(chunk);
  }

  write(line: string): void {
    if (this.#isCut) return;
    const chunk = this.#encoder.encode(line);
    if (this.#beforeStart) {
      this.#beforeStart.push(chunk);
      this.#beforeStartBytes += chunk.byteLength;
    } else this.#enqueue(chunk);
  }

  writeIfItFits(line: string): void {
    const backlog = this.#beforeStart ? this.#beforeStartBytes : this.#backlog();
    if (backlog + Buffer.byteLength(line) <= LARGEST_BACKLOG) this.write(line);
  }

  cutIfNothingWasRead(): void {
    const backlog = this.#backlog();
    const read = this.#backlogAtCheck + this.#writtenSinceCheck - backlog;
    if (this.#backlogAtCheck > 0 && read === 0) this.cut();
    this.#backlogAtCheck = backlog;
    this.#writtenSinceCheck = 0;
  }

  cut(): void {
    this.#isCut = true;
    if (!this.#beforeStart) void this.end();
  }

  end(): Promise<void> {
    this.#ending ??= this.#finish();
    return this.#ending;
  }

  #backlog(): number {
    return LARGEST_BACKLOG - (this.#controller.desiredSize ?? LARGEST_BACKLOG);
  }

  #enqueue(chunk: Uint8Array): void {
    if (this.#isCut) return;
    this.#writtenSinceCheck += chunk.byteLength;
    this.#controller.enqueue(chunk);
  }

  async #finish(): Promise<void> {
    for (const timer of this.#timers) clearTimeout(timer);
    await this.#cleanUp();
    if (this.#isCut) this.#controller.error(new ConnectionCutError());
    else this.#controller.close();
    this.#isCut = true;
    this.#hasEnded();
  }
}
