import Database from 'better-sqlite3';

// 本地离线收件箱队列。NAS Vikunja 是唯一真相源，这里只是待发队列：
// queue() 返回非 sent 全集（含 failed，供补投重试），按 id 升序保证先记的先投。

const SCHEMA = `
CREATE TABLE IF NOT EXISTS outbox (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL,
  created_at TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending',
  sent_at TEXT,
  error TEXT
);
`;

export class Outbox {
  #db;
  #insert;
  #queueStmt;
  #markSent;
  #markFailed;
  #counts;

  constructor(dbPath) {
    this.#db = new Database(dbPath);
    this.#db.pragma('journal_mode = WAL');
    this.#db.exec(SCHEMA);
    this.#insert = this.#db.prepare(
      'INSERT INTO outbox (title, created_at) VALUES (?, ?)'
    );
    this.#queueStmt = this.#db.prepare(
      "SELECT id, title, created_at, status, error FROM outbox WHERE status != 'sent' ORDER BY id"
    );
    this.#markSent = this.#db.prepare(
      "UPDATE outbox SET status = 'sent', sent_at = ?, error = NULL WHERE id = ?"
    );
    this.#markFailed = this.#db.prepare(
      'UPDATE outbox SET status = ?, error = ? WHERE id = ?'
    );
    this.#counts = this.#db.prepare(
      `SELECT
         COUNT(*) FILTER (WHERE status != 'sent') AS queue,
         COUNT(*) FILTER (WHERE status = 'sent') AS sent,
         COUNT(*) FILTER (WHERE status = 'failed') AS failed
       FROM outbox`
    );
  }

  enqueue(title) {
    const createdAt = new Date().toISOString();
    const r = this.#insert.run(title, createdAt);
    return { id: Number(r.lastInsertRowid) };
  }

  queue() {
    return this.#queueStmt.all();
  }

  markSent(id) {
    this.#markSent.run(new Date().toISOString(), id);
  }

  markFailed(id, error) {
    this.#markFailed.run('failed', error, id);
  }

  counts() {
    return this.#counts.get();
  }

  close() {
    this.#db.close();
  }
}
