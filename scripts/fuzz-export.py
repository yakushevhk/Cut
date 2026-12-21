#!/usr/bin/env python3
"""Randomized export smoke fuzzing for a valid project JSON.

Usage: scripts/fuzz-export.py [BASE_PROJECT.json] [SEEDS]
"""
import json, random, subprocess, os, sys

USAGE = "usage: fuzz-export.py [BASE_PROJECT.json] [SEEDS]"
if "--help" in sys.argv[1:]:
    print(USAGE)
    raise SystemExit(0)
if len(sys.argv) > 3:
    print(USAGE, file=sys.stderr)
    raise SystemExit(2)
if len(sys.argv) > 2:
    try:
        seed_count = int(sys.argv[2])
    except ValueError:
        print("SEEDS must be a positive integer", file=sys.stderr)
        raise SystemExit(2)
    if seed_count <= 0:
        print("SEEDS must be a positive integer", file=sys.stderr)
        raise SystemExit(2)
else:
    seed_count = 10

repo_root=os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
base_path=os.path.abspath(sys.argv[1] if len(sys.argv)>1 else os.path.join(repo_root,'examples/showcase/showcase.project.json'))
if not os.path.exists(base_path):
    print(f"base project not found: {base_path}", file=sys.stderr)
    raise SystemExit(2)
base=json.load(open(base_path))
base_dir=os.path.dirname(base_path)
# The mutated project is written under /tmp, so project-relative media paths
# must be made absolute before randomization; otherwise they resolve beside
# the temporary JSON rather than beside the source project.
def absolutize_asset(asset):
    path=asset.get('path')
    if path and not os.path.isabs(path):
        asset['path']=os.path.join(base_dir,path)
    proxy=asset.get('proxy_path')
    if proxy and not os.path.isabs(proxy):
        asset['proxy_path']=os.path.join(base_dir,proxy)
for track in base.get('tracks',[]):
    for clip in track.get('clips',[]):
        absolutize_asset(clip.get('asset',{}))
for asset in base.get('media_pool',[]):
    absolutize_asset(asset)
# Overlay randomization can choose this tiny image; create it deterministically
# instead of depending on leftover machine state.
subprocess.run(['ffmpeg','-hide_banner','-loglevel','error','-y','-f','lavfi','-i','color=white:size=64x64:duration=0.1','-frames:v','1','/tmp/white.png'],check=False)
fails=[]
for seed in range(seed_count):
    random.seed(seed+1000)
    d=json.loads(json.dumps(base))
    d['name']=f'fuzz{seed}'
    # keep only the template's primary video track; otherwise inherited text,
    # overlay, and music clips make the expected-duration calculation invalid
    d['tracks']=d['tracks'][:1]
    clips=[]
    n=random.randint(1,5)
    t=0.0
    for i in range(n):
        c=json.loads(json.dumps(base['tracks'][0]['clips'][0]))
        c['id']=f'c{i}'
        c['timeline_start']=t
        c['duration']=round(random.uniform(0.2,1.0),2)
        c['source_in']=0.0
        c['speed']=random.choice([0.5,1.0,1.0,2.0,4.0])
        if random.random()<0.3: c['reverse']=True
        # the source template may already carry a transition id; copied clips
        # must start clean or duplicated ids fail project validation
        c.pop('transition_out',None)
        has_transition = random.random()<0.4 and i<n-1
        if has_transition:
            c['transition_out']={'id':f't{i}','kind':random.choice(['dissolve','wipe_left','fade_black','slide_up']),'duration':0.1,'alignment':random.choice(['center','start','end'])}
        if random.random()<0.4:
            c['effects']=[{'id':'fx','kind':random.choice(['brightness','vignette','grayscale','noise','pixelate','camera_shake','emboss','scanlines','mirror','glitch','vhs','old_film','edge_detect','posterize','chromatic_aberration','lens_distortion','skin_smooth','amplify']),'enabled':True,'params':{'amount':0.3,'size':8.0}}]
        if random.random()<0.5:
            # keyframed transform animation: scale/rotation/position/opacity
            dur=c['duration']
            def kf(prop,points):
                return {'property':prop,'points':[{'time':a,'value':b,'easing':'linear'} for a,b in points]}
            c.setdefault('keyframes',[])
            if random.random()<0.6:
                c['keyframes'].append(kf('transform.scale_x',[(0.0,random.uniform(0.3,1.0)),(dur,random.uniform(0.7,1.5))]))
                c['keyframes'].append(kf('transform.scale_y',[(0.0,random.uniform(0.3,1.0)),(dur,random.uniform(0.7,1.5))]))
            if random.random()<0.4:
                c['keyframes'].append(kf('transform.rotation_degrees',[(0.0,random.uniform(-90,90)),(dur,random.uniform(-90,90))]))
            if random.random()<0.4:
                c['keyframes'].append(kf('transform.x',[(0.0,random.uniform(-200,200)),(dur,random.uniform(-200,200))]))
            if random.random()<0.4:
                c['keyframes'].append(kf('opacity',[(0.0,random.uniform(0.0,1.0)),(dur,random.uniform(0.3,1.0))]))
        clips.append(c)
        t+=c['duration']
        if random.random()<0.2 and not has_transition: t+=0.2  # gap
    d['tracks'][0]['clips']=clips
    has_overlay=random.random()<0.7
    if has_overlay:
        ov=json.loads(json.dumps(base['tracks'][0]))
        ov['id']='ov'+str(seed)
        ovc=json.loads(json.dumps(base['tracks'][0]['clips'][0]))
        ovc['id']='ovc'+str(seed)
        ovc['timeline_start']=0.0; ovc['duration']=0.6; ovc['source_in']=0.0; ovc['speed']=1.0; ovc['reverse']=False
        ovc.pop('transition_out',None)
        if random.random()<0.5:
            ovc['asset']={'id':'im','name':'im','path':'/tmp/white.png','type':'image'}
        if random.random()<0.5:
            ovc['mask']={'kind':random.choice(['ellipse','rectangle','linear']),'x':0.2,'y':0.2,'width':0.5,'height':0.5,'feather':0.1,'invert':False,'rotation_degrees':0.0,'points':[]}
        if random.random()<0.5:
            ovc['blend_mode']=random.choice(['screen','multiply','overlay','add','darken'])
        if random.random()<0.4:
            # second overlay clip with a transition between them
            ovc2=json.loads(json.dumps(ovc))
            ovc2['id']='ovc2'+str(seed)
            ovc2['timeline_start']=ovc['timeline_start']+ovc['duration']
            ovc2['mask']=None
            ovc['transition_out']={'id':'ovt'+str(seed),'kind':'dissolve','duration':min(0.2,ovc['duration']/2),'alignment':'center'}
            ov['clips']=[ovc,ovc2]
        else:
            ovc.pop('transition_out',None)
            ov['clips']=[ovc]
        d['tracks'].append(ov)
    # random audio track clips — sometimes extending past the primary end
    audio_end=0.0
    if random.random()<0.6:
        at=json.loads(json.dumps(base['tracks'][0]))
        at['id']='au'+str(seed)
        at['kind']='audio'
        aclips=[]
        nac=random.randint(1,3)
        tpos=0.0
        for j in range(nac):
            ac=json.loads(json.dumps(base['tracks'][0]['clips'][0]))
            ac['id']=f'ac{seed}-{j}'
            ac['duration']=round(random.uniform(0.2,1.2),2)
            ac['timeline_start']=round(tpos,2)
            ac['source_in']=0.0
            ac['speed']=1.0
            ac['reverse']=False
            ac.pop('transition_out',None)
            ac.pop('effects',None)
            if random.random()<0.4:
                ac['volume']=round(random.uniform(0.2,1.0),2)
            aclips.append(ac)
            tpos+=ac['duration']
            if random.random()<0.3: tpos+=0.15  # audio gap
        at['clips']=aclips
        d['tracks'].append(at)
        audio_end=aclips[-1]['timeline_start']+aclips[-1]['duration']
    p=f'/tmp/fz{seed}.json'
    json.dump(d, open(p,'w'))
    out=f'/tmp/fz{seed}.mp4'
    r=subprocess.run(['cargo','run','--quiet','--bin','rustcut','--','export',p,out],cwd=repo_root,capture_output=True,timeout=280,env={**os.environ})
    ok = r.returncode==0
    dur=None
    if ok:
        pr=subprocess.run(['ffprobe','-v','error','-show_entries','format=duration','-of','csv=p=0',out],capture_output=True)
        try: dur=float(pr.stdout.decode().strip())
        except: dur=None
    # expected duration: last clip end (since no clip) — gaps included
    expected=max(c['timeline_start']+c['duration'] for c in clips)
    if has_overlay:
        ovtrack=[tr for tr in d['tracks'] if tr['id']=='ov'+str(seed)]
        overlay_end=max((c['timeline_start']+c['duration'] for tr in ovtrack for c in tr['clips']),default=0.0)
        expected=max(expected,overlay_end)
    expected=max(expected,audio_end)
    status='ok' if ok and dur and abs(dur-expected)<0.35 else 'MISMATCH'
    if not ok: status='FAIL'
    print(f'seed{seed}: {status} expected={expected:.2f} got={dur}')
    if status!='ok':
        fails.append((seed, r.stderr.decode()[-200:] if not ok else f'dur {dur} vs {expected}'))
print('FAILURES:', len(fails))
for f in fails: print(f)
raise SystemExit(1 if fails else 0)
