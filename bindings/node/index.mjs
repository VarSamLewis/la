import api from './index.js';

export const {
  connect, decimal, Connection, LaError, DatabaseError, ProgrammingError,
  OperationalError, NotSupportedError, availableBackends,
} = api;
export default api;
