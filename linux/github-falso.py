# GitHub de mentira para o testar.sh: um repositório na memória, só neste computador.
# Aceita a chave "chave_boa" e o repositório a/b. Grava a porta no arquivo do primeiro argumento.
import base64, hashlib, http.server, json, sys

T = {}
sha = lambda b: hashlib.sha256(b).hexdigest()


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(s, *a):
        pass

    def r(s, c, b=b'{}'):
        if not isinstance(b, bytes):
            b = json.dumps(b).encode()
        s.send_response(c)
        s.send_header('Content-Length', str(len(b)))
        s.end_headers()
        s.wfile.write(b)

    def faz(s):
        c = s.rfile.read(int(s.headers.get('Content-Length') or 0))
        p, R = s.path, '/repos/a/b'
        if s.headers.get('Authorization') != 'Bearer chave_boa':
            return s.r(401)
        if p == R:
            return s.r(200, {'private': True})
        if p.startswith(R + '/contents/'):
            k = p[len(R) + 10:]
            if s.command == 'GET':
                return s.r(200, {'sha': sha(T[k])}) if k in T else s.r(404)
            v = json.loads(c)
            if s.command == 'DELETE':
                if v.get('sha') != (sha(T[k]) if k in T else None):
                    return s.r(409)
                del T[k]
                print('DELETE', k, flush=True)
                return s.r(200)
            if v.get('sha') != (sha(T[k]) if k in T else None):
                return s.r(422)
            T[k] = base64.b64decode(v['content'])
            print('PUT', k, '|', v['message'], len(T[k]), flush=True)
            return s.r(201, {'content': {'sha': sha(T[k])}})
        if p == R + '/git/trees/HEAD:musicas':
            return s.r(200, {'tree': [{'path': k[8:], 'sha': sha(b)} for k, b in T.items() if k.startswith('musicas/')]})
        for b in T.values():
            if '/git/blobs/' in p and sha(b) == p.split('/')[-1]:
                return s.r(200, b)
        s.r(404)

    do_GET = do_PUT = do_DELETE = faz


s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
open(sys.argv[1], 'w').write(str(s.server_port))
s.serve_forever()
