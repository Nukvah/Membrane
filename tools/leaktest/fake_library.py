#!/usr/bin/env python3
"""Writes made-up .torrent files shaped like a big library, for idle_memory: one torrent of
68,258 files and 112,451 pieces, and 74 smaller ones (344,354 pieces between them). No data
is written, only the .torrent files (about 13 MB).

    python3 tools/leaktest/fake_library.py OUT_DIR [v1|v2|hybrid]

v2 and hybrid libraries have the same files and pieces, each file a whole number of pieces
(so a hybrid needs no padding files), with piece layers whose roots check out.
"""
import os, sys, random, hashlib
def be(x):
    if isinstance(x,int): return b"i%de"%x
    if isinstance(x,str): x=x.encode()
    if isinstance(x,bytes): return b"%d:"%len(x)+x
    if isinstance(x,list): return b"l"+b"".join(be(i) for i in x)+b"e"
    if isinstance(x,dict): return b"d"+b"".join(be(k)+be(v) for k,v in sorted(x.items(), key=lambda kv: kv[0].encode() if isinstance(kv[0],str) else kv[0]))+b"e"
out=sys.argv[1]; os.makedirs(out,exist_ok=True)
version=sys.argv[2] if len(sys.argv)>2 else "v1"
random.seed(1)
H=lambda a,b: hashlib.sha256(a+b).digest()
def root_of_layer(nodes, pad):
    while len(nodes)>1:
        if len(nodes)%2: nodes=nodes+[pad]
        nodes=[H(nodes[i],nodes[i+1]) for i in range(0,len(nodes),2)]
        pad=H(pad,pad)
    return nodes[0]
def torrent(name, files, pieces, plen):
    if version=="v1":
        total=pieces*plen
        info={"name":name,"piece length":plen,"pieces":os.urandom(20*pieces)}
        if files==1: info["length"]=total
        else:
            per=total//files; fl=[]
            for i in range(files):
                l=per if i<files-1 else total-per*(files-1)
                fl.append({"length":l,"path":["Volume %03d"%(i//500),"page %05d.jpg"%i]})
            info["files"]=fl
        return be({"announce":"udp://tracker.invalid:6969/announce","info":info})
    pad=bytes(32)
    for _ in range((plen//16384).bit_length()-1): pad=H(pad,pad)
    per=max(1,pieces//files); counts=[per]*(files-1)+[pieces-per*(files-1)]
    paths=[[name]] if files==1 else [["Volume %03d"%(i//500),"page %05d.jpg"%i] for i in range(files)]
    tree={}; layers={}; fl=[]
    for path,n in zip(paths,counts):
        if n>1:
            layer=[os.urandom(32) for _ in range(n)]
            root=root_of_layer(layer,pad); layers[root]=b"".join(layer)
        else: root=os.urandom(32)
        node=tree
        for c in path[:-1]: node=node.setdefault(c,{})
        node[path[-1]]={"":{"length":n*plen,"pieces root":root}}
        fl.append({"length":n*plen,"path":path})
    info={"name":name,"piece length":plen,"meta version":2,"file tree":tree}
    if version=="hybrid":
        info["pieces"]=os.urandom(20*pieces)
        if files==1: info["length"]=pieces*plen
        else: info["files"]=fl
    return be({"announce":"udp://tracker.invalid:6969/announce","info":info,"piece layers":layers})
with open(f"{out}/big.torrent","wb") as f: f.write(torrent("Moonforge Archive",68258,112451,4<<20))
rest = 344354
for i in range(74):
    files=265 if i==0 else (random.choice([1]*8+[3,12,20]))
    p=rest//74
    with open(f"{out}/t{i:02d}.torrent","wb") as f: f.write(torrent(f"Starfall {i:02d}",files,p,1<<20))
