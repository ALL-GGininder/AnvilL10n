"""獨立比對匯出檔與原圖：zip 項目、未改檔案、未改區塊、改動區塊的非文字內容與 NBT 型別。"""
import sys,zipfile,io,zlib,struct,hashlib,collections
sys.stdout.reconfigure(encoding='utf-8')
A,B=(zipfile.ZipFile(p) for p in sys.argv[1:3]); st=collections.Counter(); diff=[]
n=lambda z:[i.filename for i in z.infolist()]
print('外層清單與順序相同',n(A)==n(B),len(n(A)))
SZ={1:1,2:2,3:4,4:8,5:4,6:8}
def rs(b,p): l=int.from_bytes(b[p:p+2],'big'); return b[p+2:p+2+l],p+2+l
def rv(b,p,t):                      # 保留型別：(型別, 原始位元組或子節點)
    if t in SZ: return (t,b[p:p+SZ[t]]),p+SZ[t]
    if t==8: s,p=rs(b,p); return (8,s),p
    if t in(7,11,12): c=int.from_bytes(b[p:p+4],'big'); e=p+4+c*{7:1,11:4,12:8}[t]; return (t,b[p:e]),e
    if t==9:
        k,c=b[p],int.from_bytes(b[p+1:p+5],'big'); p+=5; l=[]
        for _ in range(c): v,p=rv(b,p,k); l.append(v)
        return (9,k,l),p
    d={}
    while (k:=b[p]): nm,p=rs(b,p+1); d[nm],p=rv(b,p,k)
    return (10,d),p+1
def parse(b): _,p=rs(b,1); return rv(b,p,b[0])[0]
TEXT={b'messages',b'pages',b'CustomName',b'minecraft:custom_name',b'minecraft:lore',b'Command',b'minecraft:item_name',b'text'}
def cmpv(a,b,path=()):
    if a==b: return
    if any(k in TEXT for k in path): st['文字位置內的差異']+=1; return
    if a[0]==b[0]==10 and list(a[1])==list(b[1]):
        for k in a[1]: cmpv(a[1][k],b[1][k],path+(k,))
    elif a[0]==b[0]==9 and a[1]==b[1] and len(a[2])==len(b[2]):
        for i,(x,y) in enumerate(zip(a[2],b[2])): cmpv(x,y,path+(i,))
    else: diff.append((path,a[0],b[0]))
def chunks(d):
    r={}; used={}
    for i in range(1024 if len(d)>=8192 else 0):
        e=int.from_bytes(d[i*4:i*4+4],'big')
        if e:
            o,s=e>>8,e&255; L=int.from_bytes(d[o*4096:o*4096+4],'big'); r[i]=(d[4096+i*4:4100+i*4],d[o*4096+4:o*4096+4+L])
            assert L+4<=s*4096 and (o+s)*4096<=len(d),'扇區範圍錯誤'
            for q in range(o,o+s): assert q>=2 and q not in used,'扇區重疊'; used[q]=i
    assert len(d)%4096==0; return r
for name in n(A):
    a,b=A.read(name),B.read(name)
    if a==b: st['檔案完全相同']+=1; continue
    if name.endswith('.zip'):
        x,y=zipfile.ZipFile(io.BytesIO(a)),zipfile.ZipFile(io.BytesIO(b)); assert n(x)==n(y)
        ch=[k for k in n(x) if x.read(k)!=y.read(k)]; print(name.split('/')[-1],'項目',len(n(x)),'內容改變',len(ch),collections.Counter(k.rsplit('.',1)[-1] for k in ch))
    elif name.endswith('.mca'):
        x,y=chunks(a),chunks(b); assert x.keys()==y.keys(); st['改動的 mca']+=1
        for i in x:
            assert x[i][0]==y[i][0],'時間戳'
            if x[i][1]==y[i][1]: st['改動檔案中未變的區塊']+=1
            else: st['改動的區塊']+=1; cmpv(parse(zlib.decompress(x[i][1][1:])),parse(zlib.decompress(y[i][1][1:])))
    else: st['其他改動 '+name.split('/')[-1]]+=1
print(dict(st)); print('文字以外的差異',len(diff),diff[:5])
