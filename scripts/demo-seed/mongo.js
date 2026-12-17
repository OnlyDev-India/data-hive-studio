// Demo data for README and website screenshots: the shop orders as documents.
// Drops and recreates the `shop` database. Every value is fixed, so running it
// again gives the same data. The orders match postgres.sql (same formulas).
// No passwords, hashes, tokens or secrets.
//
// Run (see README.md in this folder):
//   mongosh "mongodb://127.0.0.1:27017" scripts/demo-seed/mongo.js

const names = [
  "Ava Moreno", "Liam Okafor", "Mia Lindqvist", "Noah Haddad", "Zoe Tanaka",
  "Ethan Brooks", "Isla Fernandes", "Lucas Novak", "Amara Singh", "Oliver Grant",
  "Chloe Dubois", "Mateo Rossi", "Hana Kim", "Felix Wagner", "Leila Nasser",
  "Jonah Price", "Nora Whitfield", "Ravi Menon", "Elena Petrova", "Samuel Adeyemi",
  "Freya Holm", "Diego Alvarez", "Yuki Sato", "Caleb Foster", "Ines Carvalho",
  "Arjun Rao", "Maya Cohen", "Theo Martin", "Sofia Ricci", "Kofi Mensah",
  "Lena Becker", "Omar Farouk", "Grace Liu", "Henry Walsh", "Priya Nair",
  "Jack Doyle", "Aisha Bello", "Max Keller", "Rosa Jimenez", "Ben Hartley",
  "Clara Jensen", "Tariq Aziz", "Emma Laurent", "Daniel Park", "Selin Arslan",
  "Hugo Lefevre", "Nina Kowalski", "Ryan Murphy", "Tara Quinn", "Victor Hale",
];

const cities = [
  "Lisbon", "Toronto", "Melbourne", "Berlin", "Osaka",
  "Austin", "Dublin", "Nairobi", "Pune", "Oslo",
];

// [sku, price], in the same order as postgres.sql (product id = index + 1).
const products = [
  ["KB-001", 89.0], ["MS-002", 29.5], ["MN-003", 249.0], ["HD-004", 39.9],
  ["CB-005", 12.0], ["LS-006", 45.0], ["WC-007", 59.0], ["HP-008", 179.0],
  ["SP-009", 79.0], ["MC-010", 99.0], ["DM-011", 19.5], ["SS-012", 109.0],
  ["SD-013", 24.0], ["MN-014", 499.0], ["LP-015", 35.0], ["CH-016", 329.0],
  ["DK-017", 189.0], ["TB-018", 149.0], ["PW-019", 42.0], ["FL-020", 55.0],
];

const statusFor = (i) => ["shipped", "shipped", "paid", "paid", "pending"][i % 5];
const start = Date.UTC(2026, 1, 1, 9, 0, 0); // 2026-02-01 09:00 UTC
const HOUR = 3600 * 1000;

const orders = [];
for (let i = 1; i <= 200; i++) {
  const c = (i * 7) % 50; // customer index, as in postgres.sql
  const items = [];
  for (let k = 0; k <= i % 3; k++) {
    const [sku, price] = products[(i * 3 + k * 7) % 20];
    items.push({ sku, qty: 1 + ((i + k) % 4), price: Decimal128.fromString(price.toFixed(2)) });
  }
  orders.push({
    _id: i,
    customer: { name: names[c], city: cities[c % 10] },
    status: statusFor(i),
    items,
    orderedAt: new Date(start + i * 17 * HOUR),
  });
}

const shop = db.getSiblingDB("shop");
shop.dropDatabase();
shop.orders.insertMany(orders);
shop.orders.createIndex({ status: 1 });

print(`shop.orders: ${shop.orders.countDocuments()} documents`);
