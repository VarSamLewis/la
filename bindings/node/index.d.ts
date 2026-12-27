export type Backend = 'duckdb' | 'sqlite';
declare const decimalBrand: unique symbol;

/** Construct with decimal(); ordinary strings bind as La String. */
export interface DecimalParameter {
  readonly value: string;
  readonly [decimalBrand]: true;
}

/** bigint -> Int; number -> Float; decimal(...) -> Decimal. */
export type Parameter = null | boolean | bigint | number | string | DecimalParameter;
export type Value = null | boolean | bigint | number | string;
export type Row = Record<string, Value>;

export interface Column {
  name: string;
  /** La type name (or the name of a declared enum). */
  type: string;
  nullable: boolean;
}

export interface QueryResult {
  columns: Column[];
  rows: Row[];
}

export class LaError extends Error {}
export class DatabaseError extends LaError {}
export class ProgrammingError extends DatabaseError { readonly code: 'LA_PROGRAMMING'; }
export class OperationalError extends DatabaseError { readonly code: 'LA_OPERATIONAL'; }
export class NotSupportedError extends DatabaseError { readonly code: 'LA_NOT_SUPPORTED'; }

export class Connection {
  private constructor();
  /** One independent query; no declarations persist between calls. */
  execute(query: string, parameters?: Record<string, Parameter>): Promise<QueryResult>;
  /** Drain submitted queries and release the database. Safe to call repeatedly. */
  close(): Promise<void>;
}

/** DuckDB is the default backend. Filenames never select the engine. */
export function connect(database?: string, options?: { backend?: Backend }): Promise<Connection>;
export function decimal(value: string): DecimalParameter;
export const availableBackends: readonly Backend[];

declare const api: {
  connect: typeof connect;
  decimal: typeof decimal;
  Connection: typeof Connection;
  LaError: typeof LaError;
  DatabaseError: typeof DatabaseError;
  ProgrammingError: typeof ProgrammingError;
  OperationalError: typeof OperationalError;
  NotSupportedError: typeof NotSupportedError;
  availableBackends: typeof availableBackends;
};
export default api;
