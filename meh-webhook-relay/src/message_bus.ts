export type MessageListener = (message: string) => void;

export interface Subscription {
  unsubscribe(): Promise<void>;
}

export interface MessageBus {
  subscribe(topics: readonly string[], listener: MessageListener): Promise<Subscription>;
  publish(topic: string, message: string, expiresInSeconds?: number): Promise<number>;
  hasSubscribers(topic: string): Promise<boolean>;

  increment(counter: string, windowSeconds: number): Promise<number>;

  acquireLease(holder: string, leaseId: string, seconds: number): Promise<string[]>;
  renewLease(holder: string, leaseId: string, seconds: number, mostLeases: number): Promise<boolean>;
  releaseLease(holder: string, leaseId: string): Promise<void>;

  findSuspensions(names: readonly string[]): Promise<(string | undefined)[]>;
  saveSuspension(name: string, suspension: string): Promise<void>;
  deleteSuspensions(names: readonly string[]): Promise<void>;

  onInterrupted(listener: () => void): () => void;
  ping(): Promise<void>;
  cleanUp(): Promise<void>;
  close(): Promise<void>;
}
