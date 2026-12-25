# Prepare the tutorial database

In this tutorial, we will create `tutorial.duckdb`, a small database that the
other La tutorials can use. You only need to create it once; later tutorials
reuse the `CUSTOMER` and `SALES` tables and their sample rows.

You need the DuckDB command-line program downloaded and available in your
terminal. Open a terminal and start DuckDB with a filename:

```sh
duckdb tutorial.duckdb
```

DuckDB opens that database file, creating it if it does not exist. At the DuckDB
prompt, create the customer table and add three rows (Mina has no sales):

```sql
CREATE TABLE CUSTOMER (
    CUSTOMER_ID INTEGER,
    NAME VARCHAR
);

INSERT INTO CUSTOMER VALUES
    (1, 'Ada'),
    (2, 'Linus'),
    (3, 'Mina');
```

Now create the sales table and add sample sales:

```sql
CREATE TABLE SALES (
    SALE_ID INTEGER,
    CUSTOMER_ID INTEGER,
    AMOUNT DECIMAL(10, 2)
);

INSERT INTO SALES VALUES
    (1, 1, 18.50),
    (2, 1, 42.00),
    (3, 2, 23.00);
```

Exit DuckDB:

```text
.quit
```

The `tutorial.duckdb` file now contains both tables. Keep it in the same
directory when a later tutorial asks you to use it. For example, the
[hello-world tutorial](hello-world.md) describes a query over `CUSTOMER`, and
the [reusable-functions guide](../how-to/write-reusable-functions.md) demonstrates a
filter over `SALES`.
