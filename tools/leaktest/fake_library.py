#!/usr/bin/env python3
"""Writes made-up .torrent files shaped like a big library, for idle_memory: one torrent of
68,258 files and 112,451 pieces, and 74 smaller ones (344,354 pieces between them). No data
is written, only the .torrent files (about 13 MB).

    python3 tools/leaktest/fake_library.py OUT_DIR
"""
import os, sys, random
def be(x):
    if isinstance(x,int): return b"i%de"%x
    if isinstance(x,str): x=x.encode()
    if isinstance(x,bytes): return b"%d:"%len(x)+x
    if isinstance(x,list): return b"l"+b"".join(be(i) for i in x)+b"e"
    if isinstance(x,dict): return b"d"+b"".join(be(k)+be(v) for k,v in sorted(x.items(), key=lambda kv: kv[0].encode() if isinstance(kv[0],str) else kv[0]))+b"e"
out=sys.argv[1]; os.makedirs(out,exist_ok=True)
random.seed(1)
def torrent(name, files, pieces, plen):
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
with open(f"{out}/big.torrent","wb") as f: f.write(torrent("Moonforge Archive",68258,112451,4<<20))
rest = 344354
for i in range(74):
    files=265 if i==0 else (random.choice([1]*8+[3,12,20]))
    p=rest//74
    with open(f"{out}/t{i:02d}.torrent","wb") as f: f.write(torrent(f"Starfall {i:02d}",files,p,1<<20))
