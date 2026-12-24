import zipfile,sys,hashlib
mine,ref=zipfile.ZipFile(sys.argv[1]),zipfile.ZipFile(sys.argv[2])
def sig(z): return {n:hashlib.sha256(z.read(n)).hexdigest() for n in z.namelist() if not n.endswith('/')}
a,b=sig(mine),sig(ref)
skip=lambda n: n=="AndroidManifest.xml" or n=="resources.arsc" or (n.startswith("res/") and n.endswith(".xml"))
only_m=sorted(set(a)-set(b)); only_r=sorted(set(b)-set(a))
diff=[n for n in a if n in b and a[n]!=b[n] and not skip(n)]
print(f"entries mine={len(a)} ref={len(b)} | only mine: {only_m[:5]} | only ref: {only_r[:5]} | content differs (non-xml/arsc): {diff[:5]} ({len(diff)})")
