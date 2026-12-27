const assert = require('node:assert/strict');
const { test } = require('node:test');
const { copyFileSync, mkdtempSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { Worker } = require('node:worker_threads');
const { DatabaseSync } = require('node:sqlite');
const la = require('..');

const SCHEMA = 'type Customer = { CUSTOMER_ID: Int, NAME: String }\n';
const QUERY = SCHEMA + 'table<Customer>("CUSTOMER") |> order_by(.CUSTOMER_ID)';
const FILTERED = 'param minimum: Int\n' + SCHEMA
  + 'table<Customer>("CUSTOMER") |> filter(.CUSTOMER_ID >= minimum) |> order_by(.CUSTOMER_ID)';
const NAMES = ['Alice', 'Bob', 'Carol', 'Darius', 'Eve', 'No Sales'];
const ROWS = NAMES.map((NAME, index) => ({ CUSTOMER_ID: BigInt(index + 1), NAME }));
const project = (type) => `param value: ${type}\n${SCHEMA}`
  + 'table<Customer>("CUSTOMER") |> select { value = value } |> limit(1)';

async function fixture(t, backend) {
  const directory = mkdtempSync(path.join(tmpdir(), 'la-node-test-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const database = path.join(directory, 'data.db');
  if (backend === 'duckdb') {
    copyFileSync(path.resolve(__dirname, '../../../examples/v0.duckdb'), database);
  } else {
    const setup = new DatabaseSync(database);
    try {
      setup.exec('CREATE TABLE CUSTOMER (CUSTOMER_ID INTEGER, NAME TEXT)');
      const insert = setup.prepare('INSERT INTO CUSTOMER VALUES (?, ?)');
      for (const [index, name] of NAMES.entries()) insert.run(index + 1, name);
    } finally { setup.close(); }
  }
  const connection = await la.connect(database, { backend });
  t.after(() => connection.close());
  return { connection, database };
}

for (const backend of la.availableBackends) {
  test(`${backend}: typed object rows and column metadata`, async t => {
    const { connection } = await fixture(t, backend);
    const result = await connection.execute(QUERY);
    assert.deepEqual(result.rows, ROWS);
    assert.deepEqual(result.columns, [
      { name: 'CUSTOMER_ID', type: 'Int', nullable: false },
      { name: 'NAME', type: 'String', nullable: false },
    ]);
    assert.equal(typeof result.rows[0].CUSTOMER_ID, 'bigint');
    const empty = await connection.execute(FILTERED, { minimum: 10n });
    assert.deepEqual(empty.rows, []);
    assert.deepEqual(empty.columns, result.columns);
  });

  test(`${backend}: native values and full signed integer range`, async t => {
    const { connection } = await fixture(t, backend);
    for (const [type, value] of [
      ['Int', -(2n ** 63n)], ['Int', 2n ** 63n - 1n], ['Float', 1.25],
      ['Bool', true], ['Bool', false], ['String', "O'Brien\0雪"], ['String', 'NULL'],
      ['String?', null],
    ]) {
      const result = await connection.execute(project(type), { value });
      assert.deepEqual(result.rows, [{ value }]);
      assert.equal(result.columns[0].nullable, type.endsWith('?'));
    }
  });

  test(`${backend}: typed named parameters and injection resistance`, async t => {
    const { connection } = await fixture(t, backend);
    assert.deepEqual((await connection.execute(FILTERED, { minimum: 5n })).rows, ROWS.slice(4));
    const query = 'param needle: String\n' + SCHEMA + 'table<Customer>("CUSTOMER") |> filter(.NAME == needle)';
    assert.deepEqual((await connection.execute(query, { needle: 'Alice' })).rows, ROWS.slice(0, 1));
    assert.deepEqual((await connection.execute(query, { needle: "x'); DROP TABLE CUSTOMER; --" })).rows, []);
    for (const parameters of [{}, { minimum: true }, { minimum: 2 }, { minimum: null },
      { minimum: 2n ** 63n }, { minimum: -(2n ** 63n) - 1n }, { unknown: 1n },
      { minimum: undefined }, { minimum: {} }, [], null, { [Symbol('x')]: 1n }]) {
      await assert.rejects(connection.execute(FILTERED, parameters), la.ProgrammingError);
    }
    assert.deepEqual((await connection.execute(QUERY)).rows, ROWS);
    const parameters = Object.assign(Object.create(null), { minimum: 5n });
    assert.deepEqual((await connection.execute(FILTERED, parameters)).rows, ROWS.slice(4));
  });

  test(`${backend}: errors do not poison the connection or retain declarations`, async t => {
    const { connection } = await fixture(t, backend);
    for (const query of ['not valid La !', SCHEMA, QUERY + '\n' + QUERY,
      'table<Customer>("CUSTOMER")', SCHEMA + 'table<Customer>("missing")', 42]) {
      await assert.rejects(connection.execute(query), la.ProgrammingError);
    }
    const pending = [
      connection.execute(FILTERED, { minimum: 5n }),
      connection.execute('invalid La !'),
      connection.execute(FILTERED, { minimum: 6n }),
    ];
    const results = await Promise.allSettled(pending);
    assert.deepEqual(results[0].value.rows, ROWS.slice(4));
    assert.ok(results[1].reason instanceof la.ProgrammingError);
    assert.equal(results[1].reason.code, 'LA_PROGRAMMING');
    assert.deepEqual(results[2].value.rows, ROWS.slice(5));
  });

  test(`${backend}: assertion preflights survive downstream filtering`, async t => {
    const { connection } = await fixture(t, backend);
    const source = 'param minimum: Int\n' + SCHEMA
      + 'table<Customer>("CUSTOMER") |> assert(.CUSTOMER_ID >= minimum, "minimum") |> filter(false)';
    await assert.rejects(connection.execute(source, { minimum: 2n }), error => {
      assert.ok(error instanceof la.OperationalError);
      assert.match(error.message, /assertion failed: minimum/);
      assert.equal(error.code, 'LA_OPERATIONAL');
      return true;
    });
    assert.deepEqual((await connection.execute(source, { minimum: 1n })).rows, []);
    assert.deepEqual((await connection.execute(QUERY)).rows, ROWS);
  });

  test(`${backend}: close drains submitted queries and rejects new ones`, async t => {
    const { connection } = await fixture(t, backend);
    const queries = Array.from({ length: 16 }, () => connection.execute(QUERY));
    const closed = connection.close();
    assert.equal(connection.close(), closed);
    await assert.rejects(connection.execute(QUERY), la.ProgrammingError);
    const results = await Promise.all(queries);
    await closed;
    for (const result of results) assert.deepEqual(result.rows, ROWS);
    await connection.close();
  });

  test(`${backend}: connections are independent and openings do not deadlock the pool`, async t => {
    const { database } = await fixture(t, backend);
    const connections = await Promise.all(Array.from({ length: 12 }, () => la.connect(database, { backend })));
    try {
      const results = await Promise.all(connections.map(c => c.execute(QUERY)));
      for (const result of results) assert.deepEqual(result.rows, ROWS);
    } finally { await Promise.all(connections.map(c => c.close())); }
  });

  test(`${backend}: special result keys are safe own properties`, async t => {
    const { connection } = await fixture(t, backend);
    const source = SCHEMA + 'table<Customer>("CUSTOMER") |> select { __proto__ = .NAME, constructor = .CUSTOMER_ID } |> limit(1)';
    const { rows } = await connection.execute(source);
    assert.equal(Object.getPrototypeOf(rows[0]), Object.prototype);
    assert.ok(Object.hasOwn(rows[0], '__proto__'));
    assert.equal(rows[0].__proto__, 'Alice');
    assert.equal(rows[0].constructor, 1n);
  });
}

test('DuckDB exact decimal parameters and results', { skip: !la.availableBackends.includes('duckdb') }, async t => {
  const { connection } = await fixture(t, 'duckdb');
  for (const [type, text] of [
    ['Decimal', '1234567890123456.12'],
    ['Decimal(38,18)', '12345678901234567890.123456789012345678'],
    ['Decimal(38,0)', '99999999999999999999999999999999999999'],
  ]) {
    const result = await connection.execute(project(type), { value: la.decimal(text) });
    // Bare Decimal has a fixed default scale, so compare after trimming zeroes.
    assert.equal(result.rows[0].value.replace(/(\.\d*?)0+$/, '$1').replace(/\.$/, ''), text);
    assert.equal(result.columns[0].type, 'Decimal');
    assert.equal(typeof result.rows[0].value, 'string');
  }
  for (const value of [1.25, '1.25', la.decimal('999999999999999999999999999999999999999999')]) {
    await assert.rejects(connection.execute(project('Decimal'), { value }), la.ProgrammingError);
  }
  const sqlite = await la.connect(':memory:', { backend: 'sqlite' });
  await sqlite.close();
});

test('opening errors and public error hierarchy', async () => {
  await assert.rejects(la.connect(':memory:', { backend: 'unknown' }), la.NotSupportedError);
  for (const [database, options] of [[42, {}], [':memory:', null], [':memory:', { backend: 42 }]]) {
    await assert.rejects(la.connect(database, options), la.ProgrammingError);
  }
  const directory = mkdtempSync(path.join(tmpdir(), 'la-node-open-'));
  try {
    for (const backend of la.availableBackends) {
      await assert.rejects(la.connect(path.join(directory, 'missing', 'data.db'), { backend }), la.OperationalError);
    }
  } finally { rmSync(directory, { recursive: true, force: true }); }
  assert.ok(la.ProgrammingError.prototype instanceof la.DatabaseError);
  assert.ok(la.DatabaseError.prototype instanceof la.LaError);
  assert.throws(() => new la.Connection(), la.ProgrammingError);
  for (const value of [1.25, '1e2', 'NaN', 'Infinity', '']) {
    assert.throws(() => la.decimal(value), la.ProgrammingError);
  }
});

test('query execution leaves the JavaScript event loop responsive', async t => {
  const { connection } = await fixture(t, 'sqlite');
  const source = SCHEMA + `
    let rows = table<Customer>("CUSTOMER")
    let pairs = rows
      |> inner_join(rows, (a, b) -> true)
      |> select { CUSTOMER_ID = a.CUSTOMER_ID }
    let groups = pairs
      |> inner_join(pairs, (a, b) -> true)
      |> select { CUSTOMER_ID = a.CUSTOMER_ID }
    groups
      |> inner_join(groups, (a, b) -> true)
      |> aggregate { total = count() }
  `;
  let ticks = 0;
  const timer = setInterval(() => { ticks += 1; }, 1);
  try {
    const result = await connection.execute(source);
    assert.deepEqual(result.rows, [{ total: 6n ** 8n }]);
    assert.ok(ticks > 0, 'timers must run while the database scans the cross product');
  } finally { clearInterval(timer); }
});

test('CommonJS, ESM and worker-thread imports', async () => {
  assert.equal(la.default, la);
  assert.equal(require('la-query').connect, la.connect);
  const esm = await import('la-query');
  assert.equal(esm.connect, la.connect);
  assert.equal(esm.default.decimal, la.decimal);
  const worker = new Worker(`
    const { parentPort } = require('node:worker_threads');
    const la = require(${JSON.stringify(path.resolve(__dirname, '..'))});
    (async () => {
      const connection = await la.connect(':memory:', { backend: la.availableBackends[0] });
      await connection.close();
      parentPort.postMessage(la.availableBackends);
    })().catch(error => { throw error; });
  `, { eval: true });
  const backends = await new Promise((resolve, reject) => {
    worker.once('message', resolve);
    worker.once('error', reject);
  });
  assert.deepEqual(backends, la.availableBackends);
  await worker.terminate();
});
