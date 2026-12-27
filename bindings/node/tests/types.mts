import api, { connect, decimal, type QueryResult } from 'la-query';

async function checkEsm() {
  const connection = await connect();
  const result: QueryResult = await connection.execute('La source', { minimum: decimal('30.00') });
  await connection.close();
  return { api, result };
}
void checkEsm;
