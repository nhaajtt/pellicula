import io, os, subprocess, segno, zxingcpp, cv2, numpy as np
from PIL import Image
age=os.path.abspath('age-dl/x/age/age-keygen.exe')
o=subprocess.run([age],capture_output=True,text=True); pub=[l.split(': ')[1] for l in (o.stdout+o.stderr).splitlines() if 'ublic key' in l][0]
q=segno.make(pub.upper(),error='M',boost_error=False)
buf=io.BytesIO(); q.save(buf,kind='png',scale=8,border=4); base=Image.open(buf).convert('L')
rng=np.random.default_rng(1)
def trial(px,blur,rot,noise,jpg):
    im=base.resize((px,px),Image.BILINEAR).rotate(rot,expand=True,fillcolor=255,resample=Image.BICUBIC)
    a=np.array(im).astype(np.float32)
    if blur: a=cv2.GaussianBlur(a,(0,0),blur)
    a=a+rng.normal(0,noise,a.shape); a=np.clip(a,0,255).astype(np.uint8)
    im=Image.fromarray(a); b=io.BytesIO(); im.save(b,'JPEG',quality=jpg); im=Image.open(b)
    arr=np.array(im)
    z=zxingcpp.read_barcodes(arr); c=cv2.QRCodeDetector().detectAndDecode(arr)[0]
    return bool(z and z[0].text.lower()==pub), c.lower()==pub
print('modules 145 incl border; px per module = px/145')
for px in (1100,700,500,380,290):
    row=[]
    for blur,rot,noise,jpg in ((0,0,0,90),(1.0,3,6,70),(1.5,7,10,50)):
        row.append(trial(px,blur,rot,noise,jpg))
    print(px, round(px/145,2),'px/module', row)
