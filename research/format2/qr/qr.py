import sys, subprocess, io
import segno, zxingcpp, cv2, numpy as np
from PIL import Image
age='age-dl/x/age/age-keygen.exe'; import os; age=os.path.abspath(age)
out=subprocess.run([age],capture_output=True,text=True)
pub=[l.split(': ')[1] for l in (out.stdout+out.stderr).splitlines() if 'ublic key' in l][0]
print('recipient chars',len(pub))
for text,label in ((pub.upper(),'upper'),(pub,'lower')):
  for err in 'LMQ':
    try:
        q=segno.make(text,error=err,boost_error=False)
    except Exception as e:
        print(label,err,'fail',e);continue
    print(label,err,'version',q.version,'mode',q.mode,'modules',q.symbol_size(border=0)[0])
    # render at module scale s, border 4, then JPEG q and downscale; decode
    res=[]
    for scale in (2,3,4,6,8):
        buf=io.BytesIO(); q.save(buf,kind='png',scale=scale,border=4)
        img=Image.open(buf).convert('L')
        ok=[]
        for jpg in (None,60):
            im=img
            if jpg:
                b=io.BytesIO(); im.save(b,'JPEG',quality=jpg); im=Image.open(b)
            r=zxingcpp.read_barcodes(np.array(im))
            ok.append(bool(r and r[0].text.lower()==pub))
        res.append((scale,img.size[0],ok))
    print('  ',res)
