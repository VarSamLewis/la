'use strict';

const native = require('./la.node');
const decimalValues = new WeakMap();
const connectionToken = Symbol('La connection');

class LaError extends Error {
  constructor(message, options) {
    super(message, options);
    this.name = new.target.name;
  }
}
class DatabaseError extends LaError {}
class ProgrammingError extends DatabaseError {
  code = 'LA_PROGRAMMING';
}
class OperationalError extends DatabaseError {
  code = 'LA_OPERATIONAL';
}
class NotSupportedError extends DatabaseError {
  code = 'LA_NOT_SUPPORTED';
}

function translateError(error) {
  const match = /^\[(LA_PROGRAMMING|LA_OPERATIONAL|LA_NOT_SUPPORTED)\] ([\s\S]*)$/.exec(error.message);
  if (!match) return error;
  const Type = {
    LA_PROGRAMMING: ProgrammingError,
    LA_OPERATIONAL: OperationalError,
    LA_NOT_SUPPORTED: NotSupportedError,
  }[match[1]];
  return new Type(match[2], { cause: error });
}

/** Mark an exact fixed-point Decimal parameter, distinct from a String. */
function decimal(value) {
  if (typeof value !== 'string' || !/^[+-]?\d+(?:\.\d+)?$/.test(value)) {
    throw new ProgrammingError('decimal() requires an exact fixed-point string (value omitted)');
  }
  const parameter = Object.freeze({ value });
  decimalValues.set(parameter, value);
  return parameter;
}

function encodeParameters(parameters) {
  if (parameters === null || typeof parameters !== 'object'
      || ![Object.prototype, null].includes(Object.getPrototypeOf(parameters))) {
    throw new ProgrammingError('parameters must be an object of named values');
  }
  if (Object.getOwnPropertySymbols(parameters).length !== 0) {
    throw new ProgrammingError('parameter names must be strings');
  }
  return Object.entries(parameters).map(([name, value]) => {
    let encoded;
    if (value === null) encoded = { kind: 'null' };
    else if (typeof value === 'bigint') encoded = { kind: 'int', text: value.toString() };
    else if (typeof value === 'number') encoded = { kind: 'float', number: value };
    else if (typeof value === 'boolean') encoded = { kind: 'bool', boolean: value };
    else if (typeof value === 'string') encoded = { kind: 'string', text: value };
    else if (typeof value === 'object' && decimalValues.has(value)) {
      encoded = { kind: 'decimal', text: decimalValues.get(value) };
    } else {
      throw new ProgrammingError(`unsupported value for parameter \`${name}\` (value omitted)`);
    }
    return { name, value: encoded };
  });
}

function decode(value) {
  switch (value.kind) {
    case 'null': return null;
    case 'int': return BigInt(value.text);
    case 'float': return value.number;
    case 'bool': return value.boolean;
    case 'string':
    case 'decimal': return value.text;
    default: throw new OperationalError('native addon returned an unsupported value type');
  }
}

class Connection {
  #native;
  #closed = false;
  #closePromise;

  constructor(token, handle) {
    if (token !== connectionToken) throw new ProgrammingError('use await connect() to open a connection');
    this.#native = handle;
  }

  async execute(query, parameters = {}) {
    if (this.#closed) throw new ProgrammingError('connection is closed');
    if (typeof query !== 'string') throw new ProgrammingError('query must be a La source string');
    const bindings = encodeParameters(parameters);
    try {
      const result = await this.#native.execute(query, bindings);
      return {
        columns: result.columns,
        // fromEntries safely defines keys such as __proto__ as own properties.
        rows: result.rows.map(row => Object.fromEntries(
          row.map((value, index) => [result.columns[index].name, decode(value)])
        )),
      };
    } catch (error) {
      throw translateError(error);
    }
  }

  close() {
    if (this.#closePromise) return this.#closePromise;
    this.#closed = true;
    try {
      this.#closePromise = this.#native.close().catch(error => { throw translateError(error); });
    } catch (error) {
      this.#closePromise = Promise.reject(translateError(error));
    }
    return this.#closePromise;
  }
}

async function connect(database = ':memory:', options = {}) {
  if (typeof database !== 'string') throw new ProgrammingError('database must be a path string');
  if (options === null || typeof options !== 'object' || Array.isArray(options)) {
    throw new ProgrammingError('connection options must be an object');
  }
  const backend = options.backend ?? 'duckdb';
  if (typeof backend !== 'string') throw new ProgrammingError('backend must be a string');
  try {
    return new Connection(connectionToken, await native.connectNative(database, backend));
  } catch (error) {
    throw translateError(error);
  }
}

module.exports = {
  connect,
  decimal,
  Connection,
  LaError,
  DatabaseError,
  ProgrammingError,
  OperationalError,
  NotSupportedError,
  availableBackends: Object.freeze(native.availableBackends()),
};
// Match the declared default export even for TypeScript CommonJS consumers
// that compile without esModuleInterop.
module.exports.default = module.exports;
