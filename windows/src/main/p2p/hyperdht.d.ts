// Types minimaux de hyperdht (la bibliothèque n'en fournit pas). Seules les fonctions utilisées.
declare module 'hyperdht' {
  import type { EventEmitter } from 'node:events';
  export interface KeyPair {
    publicKey: Buffer;
    secretKey: Buffer;
  }
  export interface NoiseStream extends EventEmitter {
    remotePublicKey: Buffer;
    publicKey: Buffer;
    write(b: Buffer | string): boolean;
    end(): void;
    destroy(e?: Error): void;
    pause(): this;
    resume(): this;
    pipe<T>(dest: T): T;
    setKeepAlive(ms: number): void;
    destroyed: boolean;
  }
  export interface DhtServer extends EventEmitter {
    listen(keyPair: KeyPair): Promise<void>;
    close(): Promise<void>;
  }
  export interface Query extends AsyncIterable<{ peers: { publicKey: Buffer }[] }> {
    finished(): Promise<void>;
    destroy(): void;
  }
  export default class DHT extends EventEmitter {
    constructor(opts?: Record<string, unknown>);
    static keyPair(seed?: Buffer): KeyPair;
    ready(): Promise<void>;
    createServer(opts: { firewall?: (remotePublicKey: Buffer) => boolean }, onConnection: (s: NoiseStream) => void): DhtServer;
    connect(publicKey: Buffer, opts?: { keyPair?: KeyPair }): NoiseStream;
    lookup(topic: Buffer): Query;
    announce(topic: Buffer, keyPair: KeyPair, relayAddresses?: unknown[]): Query;
    unannounce(topic: Buffer, keyPair: KeyPair): Promise<void>;
    destroy(): Promise<void>;
    firewalled: boolean;
    host: string | null;
  }
}
