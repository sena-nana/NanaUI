"""E0 cross-check for UiScene: every function a primitive build can reach that
looks up a node by id is listed here with what it reads and what builds the
reader again.

A node's primitives are kept until something names the node, so a value a build
takes from another node needs a rule that names it. The call closure is by
function name: it over-approximates, and names in STOP are not followed. It says
that a lookup is listed, not that the rule beside it is right.
See e0-read-inventory.md, section 8.

Usage: python3 research/geometry-dependencies/check_scene_reads.py [--sites]
"""
import collections, glob, os, re, sys
R=os.path.abspath(os.path.join(os.path.dirname(__file__),'../../crates/nana-ui-scene/src/scene'))+'/'
ENTRY='build_node_primitives_from_extracted reproject_node_primitives rebuild_node_primitives_with_extracted'.split()
STOP=set('new get insert remove iter len push extend contains entry clone take update min max map of from then is_empty set drain retain clear begin end at next find default record'.split())
LISTED={}
def c(rule,names):
    for n in names.split(): LISTED[n]=rule
c('own','build_node_primitives_from_extracted reproject_node_primitives rebuild_node_primitives_with_extracted has_custom_paint splits_paint is_opacity_group presents_filter is_filter_group dest_filter_applies has_extracted_child primitive_visual_node prepare_custom_paint')
c('ancestor transform, clip, opacity, 3D context','ancestor_state_mut compute_ancestor_state ancestor_nodes ancestor_ids clip_chain_parents fold_ancestor_chain fold_ancestor_chain_inner fold_node_for_child fold_ancestor_at resolve_handed_down handed_down_mut handed_down_non_following visual_ancestor_opacity node_descends_from hanging_branch_transform_with hanging_transform_with sticky_translation_with with_sticky_translation_at')
c('glyph above','inside_ancestor_glyph_mut ancestor_answer is_descendant_of_icon_visual is_descendant_of_rasterized_svg')
c('text of the parent','parent_already_paints_text icon_y_aligned_to_adjacent_text')
c('place on the page','placed_origin placed_origin_mut placed_origin_uncached placed_origin_uncached_raw origins_for origin rebuild_origin rebuild_paint_origin rebuild_layout rebuild_logical_transform')
c('branch it hangs from','effective_visual_parent effective_overlay_visual_parent resolve_scene_overlay_mount visual_parent_of visual_ancestor_nodes resolve_overlay_mount_z')
c('paint order','is_visual_stacking_group visual_node_z_and_stops group_prefix group_prefix_memo order_stack_reusing scene_order_key order_key is_stacking_group')
# Reached by a shared name only.
# The projection tables, derived when drawn, and the primitive store's own `nodes`.
c('not a build','settle reach holds_apart box_apart under give_place take_place links_of')
fns=collections.defaultdict(list)
for f in sorted(glob.glob(R+'**/*.rs',recursive=True))+[R[:-1]+'.rs']:
    if '/tests' in f or 'derived_counts' in f or 'bin_hash' in f: continue
    s=re.sub(r"""'\\?"'|//[^\n]*|"(?:\\[\s\S]|[^"\\])*\"""",lambda m:re.sub(r'[^\n]',' ',m.group()),open(f).read())
    for m in re.finditer(r'\bfn (\w+)(?:[^;{\[]|\[[^\]{]*\]|\[)*?\{',s):
        i=m.end();d=1
        while d and i<len(s): d+=(s[i]=='{')-(s[i]=='}');i+=1
        fns[m.group(1)].append((os.path.relpath(f,R),s[:m.start()].count('\n')+1,s[m.end():i]))
missing=[e for e in ENTRY if e not in fns]
seen=set();q=list(ENTRY)
while q:
    n=q.pop()
    if n in seen or n not in fns: continue
    seen.add(n)
    for _,_,b in fns[n]: q+=set(re.findall(r'\b(\w+)(?:::<[^>]*>)?\(',b))-STOP
found=collections.defaultdict(list)
for n in seen:
    for f,l,b in fns[n]:
        if re.search(r'\bnodes\s*\.\s*(get|iter|values|contains_key)\b|\bnodes\s*\[|\bancestor_nodes\(|\bvisual_ancestor_nodes\(',b): found[n].append(f'{f}:{l}')
for r in sorted(set(LISTED.values())):
    print(r+':',' '.join(n+(' '+','.join(found[n]) if '--sites' in sys.argv else '') for n in sorted(found) if LISTED.get(n)==r))
bad={n:v for n,v in found.items() if n not in LISTED}
print('functions',len(seen),'lookups',len(found),'unlisted',dict(bad),'missing entry points',missing)
sys.exit(bool(bad or missing))
