/** Call a capability the Rust host registered; rejects with its error. */
export function invoke<T = unknown>(name: string, args?: unknown): Promise<T>;
