from studio import midi

def harmony(chart):
    return [[midi(n) for n in item.split()] for item in chart.strip().split('|')]

def strings(s,start,chords,gain=.2,high=True,slide=False,spread=.63):
    for voice,(inst,pan,amount) in enumerate([('cello',spread*.66,1),('viola',spread*.31,.84),('violin',-spread*.45,.795),('violin',-spread,.764)]):
        if voice==3 and not high:continue
        b=0
        while b<len(chords):
            note=chords[b][voice+1]
            if voice==0 and note>54:note-=12
            if voice==1 and note<48:note+=12
            if voice>1 and note<55:note+=12
            size=1
            if b+1<len(chords) and chords[b+1][voice+1]==chords[b][voice+1] and s.time(start+b+2,0)-s.time(start+b,0)<4.25:size+=1
            d=s.meter*size
            power=(gain[b] if isinstance(gain,list) else gain)*amount
            s.put(start+b,0,inst,note,d-.045,power,pan,wet=1.45,tilt=.32 if b%4 in (1,2) else -.16,rise=1.9 if slide else 1.18)
            b+=size

def cascade(s,b,t,inst,notes,step,gain,pan=-.35,hold=1.1,direction=1):
    if isinstance(notes,str):notes=notes.split()
    for k,n in enumerate(notes[::direction]):
        a=k/max(1,len(notes)-1)
        s.put(b,t+step*k,inst,n,hold,gain*(.68+.36*a),pan+.16*a,wet=1.46,jitter=.004)

def hits(s,b,inst,pattern,pitch=60,gain=.12,pan=None,unit=.5,length=.32):
    for i,amount in enumerate(pattern):
        if amount=='-':continue
        n=(pitch[i%len(pitch)] if isinstance(pitch,list) else pitch)
        s.put(b,i*unit,inst,n,length,float(amount)/8*gain,pan)

def ostinato(s,b,inst,notes,indices,gain,pan=None,unit=.5,length=.81,offset=0):
    for i,index in enumerate(indices):
        if index=='-':continue
        note=notes[int(index)]
        s.put(b,i*unit,inst,note+offset,length,gain*(1 if i==0 else .79 if i%2 else .9),pan)
