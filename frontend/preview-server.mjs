import http from 'node:http';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(fileURLToPath(import.meta.url));
const port = Number(process.env.PORT || 8765);
const types = {'.html':'text/html; charset=utf-8','.css':'text/css; charset=utf-8','.js':'text/javascript; charset=utf-8','.mjs':'text/javascript; charset=utf-8','.svg':'image/svg+xml','.json':'application/json'};

http.createServer(async (req,res)=>{
  try {
    const pathname = decodeURIComponent(new URL(req.url,'http://127.0.0.1').pathname);
    const relative = pathname === '/' ? 'index.html' : pathname.replace(/^\/+/, '');
    const full = path.resolve(root, relative);
    if (!full.startsWith(root + path.sep) && full !== path.join(root,'index.html')) { res.writeHead(403);res.end('Forbidden');return; }
    const body = await readFile(full);
    res.writeHead(200, {'Content-Type':types[path.extname(full)]||'application/octet-stream','Cache-Control':'no-cache'});
    res.end(body);
  } catch {
    res.writeHead(404, {'Content-Type':'text/plain; charset=utf-8'});res.end('Not found');
  }
}).listen(port,'127.0.0.1',()=>console.log(`MyShelf preview: http://127.0.0.1:${port}`));
