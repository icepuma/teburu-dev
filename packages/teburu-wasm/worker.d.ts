// Type declarations for @teburu/wasm/worker module-worker protocol.
export interface WorkerRequestBase {
  id: number | string;
  op: string;
  [key: string]: unknown;
}
export interface WorkerSuccess {
  id: number | string;
  ok: true;
  result: unknown;
}
export interface WorkerFailure {
  id: number | string;
  ok: false;
  error: {
    name: string;
    code: string;
    message: string;
    details: Record<string, unknown>;
  };
}
export type WorkerResponse = WorkerSuccess | WorkerFailure;
