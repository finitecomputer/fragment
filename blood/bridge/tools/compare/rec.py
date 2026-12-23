# rec.py TARGET_PORT PORT_FILE OUT: a TCP relay that writes what each client sent first (its HTTP heads), a connection a block.
import socket,sys,threading,os
target,pf,out=int(sys.argv[1]),sys.argv[2],sys.argv[3]
l=socket.socket(); l.bind(('127.0.0.1',0)); l.listen(200)
open(pf+'.tmp','w').write(str(l.getsockname()[1])); os.rename(pf+'.tmp',pf)
lock=threading.Lock(); n=[0]
f=open(out,'ab',buffering=0)
def pump(a,b,i):
    try:
        while True:
            d=a.recv(65536)
            if not d: break
            if i is not None:
                with lock: f.write(b'\n@@%d %d\n'%(i,len(d))+d)
            b.sendall(d)
    except OSError: pass
    try: b.shutdown(socket.SHUT_WR)
    except OSError: pass
while True:
    c,_=l.accept()
    try: s=socket.create_connection(('127.0.0.1',target))
    except OSError: c.close(); continue
    n[0]+=1
    threading.Thread(target=pump,args=(c,s,n[0]),daemon=True).start()
    threading.Thread(target=pump,args=(s,c,None),daemon=True).start()
