import api, { connect, decimal, type QueryResult, type Parameter, Connection } from 'la-query';

async function checkTypes() {
  const connection: Connection = await connect('data.duckdb', { backend: 'duckdb' });
  const value: Parameter = decimal('12.30');
  const result: QueryResult = await connection.execute('La source', { id: 1n, value });
  const field: string | number | bigint | boolean | null | undefined = result.rows[0]?.id;
  const nullable: boolean | undefined = result.columns[0]?.nullable;
  void field;
  void nullable;
  await api.connect(':memory:', { backend: 'sqlite' }).then(c => c.close());
  await connection.close();

  // @ts-expect-error Unsupported backend.
  await connect('data.db', { backend: 'postgres' });
  // @ts-expect-error Decimal inputs must be exact strings.
  decimal(12.3);
  // @ts-expect-error Unsupported parameter value.
  await connection.execute('La source', { value: new Date() });
  // @ts-expect-error Connections are opened asynchronously.
  new Connection();
}
void checkTypes;
