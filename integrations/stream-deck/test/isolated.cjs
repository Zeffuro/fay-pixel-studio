// Route the bundled SDK test to a disposable server, even when Studio is running.
const http = require("node:http");
const assert = require("node:assert/strict");
const get = http.get;
http.get = (options, callback) => {
  assert.equal(options.hostname, "127.0.0.1");
  assert.equal(options.port, 18714);
  return get({ ...options, port: Number(process.env.TEST_HTTP_PORT) }, callback);
};
