# Demo seed

A small, made up shop dataset for README and website screenshots. You get the same data every time you run it, and it has no passwords, hashes, tokens or real people in it.

It **drops and recreates** the `shop` and `shop_staging` databases on Postgres and the `shop` database on MongoDB. Run it only against your local dev containers (`docker compose up -d postgres mongodb` from the workspace root).

With `psql` and `mongosh` installed:

```sh
psql "postgres://postgres@127.0.0.1:5544/postgres" -f scripts/demo-seed/postgres.sql
mongosh "mongodb://127.0.0.1:27017" scripts/demo-seed/mongo.js
```

Without them, the containers already have both tools:

```sh
docker exec -i dh-postgres psql -U postgres -d postgres -f - < scripts/demo-seed/postgres.sql
docker exec -i dh-mongodb mongosh --quiet < scripts/demo-seed/mongo.js
```

What you get:

| Where | Contents |
| --- | --- |
| Postgres `shop` | `customers` (50), `products` (20), `orders` (200), `order_items` |
| Postgres `shop_staging` | the same, with 3 changed prices, `FL-020` removed, `CM-021` added, and a `discontinued` column on `products` |
| MongoDB `shop.orders` | the same 200 orders as documents, with the customer and items embedded |

To point at another server, swap the connection URL in the command.

If the `dh-mongodb` container keeps restarting (MongoDB 8.0 refuses to start on Linux kernel 6.19 and newer, [SERVER-121912](https://jira.mongodb.org/browse/SERVER-121912)), you can seed the DocumentDB container instead. DH Studio treats it as MongoDB, and the `mongosh` client in the image still works:

```sh
docker run --rm -v "$PWD/scripts/demo-seed:/seed:ro" mongo:8.0 \
  mongosh "mongodb://devuser:devpassword@host.docker.internal:10260/?tls=false" /seed/mongo.js
```
