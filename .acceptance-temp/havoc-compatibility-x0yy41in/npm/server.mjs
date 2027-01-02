import helper from 'helper';
if (helper !== 10) throw Error();
import http from 'node:http';

const value = '{"value":42}';
http.createServer((req, res) => {
  if (req.url === '/ready') return res.end('ok');
  function finish(healthy) {
    if (res.writableEnded) return;
    if (healthy || req.url === '/resilient') res.end(value);
    else res.writeHead(502).end('error');
  }
  const upstream = http.get(process.env.DEPENDENCY_URL, {agent:false}, response => {
    let data = '';
    response.on('data', chunk => { data += chunk; });
    response.on('end', () => finish(response.statusCode === 200 && data === value));
    response.on('error', () => finish(false));
  });
  upstream.setTimeout(100, () => upstream.destroy());
  upstream.on('error', () => finish(false));
}).listen(Number(process.env.PORT), process.env.HOST);
