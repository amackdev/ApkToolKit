import subprocess,sys,zipfile
mine,ref=sys.argv[1:3]
def dump(apk,f):
    r=subprocess.run(["aapt2","dump","xmltree","--file",f,apk],capture_output=True,text=True); return r.stdout+r.stderr
names=[n for n in zipfile.ZipFile(ref).namelist() if n.endswith(".xml") and (n=="AndroidManifest.xml" or n.startswith("res/"))]
bad=0; first=[]
for n in names:
    a,b=dump(mine,n),dump(ref,n)
    if a!=b and not (a.startswith("12-") and b.startswith("12-")) and not (a.split(" W ")[-1]==b.split(" W ")[-1]):
        bad+=1
        if len(first)<3: first.append(n)
print(f"{len(names)} xml files, {bad} differ"); 
for n in first:
    import difflib
    d=list(difflib.unified_diff(dump(ref,n).splitlines(),dump(mine,n).splitlines(),"ref","mine",lineterm="",n=0))
    print("---",n); print("\n".join(d[:14]))
