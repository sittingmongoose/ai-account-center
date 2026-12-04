import http from 'node:http';

const closingConnections = new http.Agent({ keepAlive: false });

export const harnessRequest = (baseURL, pathname, { method = 'GET', headers = {}, body } = {}) => {
  const url = new URL(pathname, baseURL);
  const payload = body === undefined ? null : Buffer.from(body, 'utf8');
  return new Promise((resolve, reject) => {
    const sent = http.request(
      {
        host: url.hostname,
        port: url.port,
        path: `${url.pathname}${url.search}`,
        method,
        agent: closingConnections,
        headers: payload === null ? headers : { ...headers, 'content-length': payload.length },
      },
      (res) => {
        const chunks = [];
        res.on('data', (chunk) => chunks.push(chunk));
        res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, bytes: Buffer.concat(chunks) }));
        res.on('error', reject);
      }
    );
    sent.on('error', reject);
    if (payload !== null) sent.write(payload);
    sent.end();
  });
};
