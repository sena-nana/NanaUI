"""E0 cross-check: every store read the three geometry consumers can reach is mapped to a model cell.

Walks a name-based call closure from each consumer's projection entry points and
collects the store fields it touches, then fails on a field with no cell.

It over-approximates (same-named functions are merged) and has blind spots: names
in STOP are not followed, and the scheduling functions are not entry points. See e0-read-inventory.md.

Usage: python3 research/geometry-dependencies/check_reads.py [--sites]
"""
import collections, glob, os, re, sys
R=os.path.abspath(os.path.join(os.path.dirname(__file__),'../../crates/nana-ui-runtime/src'))+'/'
files=[f for f in glob.glob(R+'**/*.rs',recursive=True) if not re.search(r'tests?\.rs|_tests|/tests/|verify|cold_match|oracle|layout_engine|framework|bench|^view/',f[len(R):])]
CRATES=os.path.join(R,'../..')
for crate in ('nana-ui-widgets','nana-ui-shell','nana-ui-code-editor'):
    files+=[f for f in glob.glob(os.path.join(CRATES,crate,'src/**/*.rs'),recursive=True) if not re.search(r'tests?\.rs|_tests|/tests/',f)]
KEEP={'patch_hit_branch','patch_escaped_hit','pinned_hit_entries_under','shift_hit_test_scroll','replace_hit_entries_in_place'}
fns=collections.defaultdict(list)
def strip(s):
    # blank comments and strings, keep offsets
    # A string may continue over a line end, and '"' is a character.
    return re.sub(r"""'\\?"'|//[^\n]*|"(?:\\[\s\S]|[^"\\])*\"""", lambda m: re.sub(r'[^\n]', ' ', m.group()), s)
for f in files:
    s=strip(open(f).read())
    while c := re.search(r'#\[cfg\(test\)\]\s*(?:pub(?:\([^)]*\))? )?mod \w+ \{', s):
        i = c.end(); d = 1
        while d and i < len(s):
            d += (s[i] == '{') - (s[i] == '}'); i += 1
        s = s[:c.start()] + re.sub(r'[^\n]', ' ', s[c.start():i]) + s[i:]
    for m in re.finditer(r'\bfn (\w+)(?:[^;{\[]|\[[^\]{]*\]|\[)*?\{',s):
        if '&mut self' in m.group() and m.group(1) not in KEEP: continue
        i=m.end();d=1
        while d and i<len(s):
            d+= (s[i]=='{')-(s[i]=='}'); i+=1
        body=s[m.end():i]
        # drop verification-only blocks
        body=re.sub(r'#\[cfg\((?:any\(test|test|all\(not\(test\))[^\]]*\]\s*(\{(?:[^{}]|\{(?:[^{}]|\{[^{}]*\})*\})*\}|[^;]*;)','',body)
        fns[m.group(1)].append((os.path.relpath(f,R),s[:m.start()].count('\n')+1,body))
SUB='tree|motion|invalidation|overlays_a11y|scroll|hit_index|input|text|inline|animation'
def leaves(b):
    out=set()
    for m in re.finditer(r'(?:self|world|cx\.world|ctx\.world)\s*\.\s*nodes\s*(?:\(\)\s*)?\.\s*(\w+)',b): out.add('nodes.'+m.group(1))
    for m in re.finditer(r'(?:self|world)\s*\.\s*(%s)\s*\.\s*(\w+)(?!\w*\s*\()'%SUB,b): out.add(m.group(1)+'.'+m.group(2))
    for m in re.finditer(r'\.\s*(hierarchy\s*\.\s*\w+|resolved\s*\.\s*[01]|resolved_layout|style\s*\.\s*layout|space|mount|depth|interaction|kind|document|palette_epoch|has_text|style\s*\.\s*painter|style\s*\.\s*text_\w+|inherited_writing|inherited_orientation|layout_far_start|layout_context|block_reads|dirty|render_full_epoch|render_moved_epoch|elided_view_slot|elided_view_flags|paint_text_engine|component_type_slot)\b(?!\s*\()',b): out.add('record.'+re.sub(r'\s','',m.group(1)))
    return out
STOP=set('new default clone get insert remove contains push len iter map min max mark metric is_empty take set replace union any all find filter layout paint measure update from resolve then width height bounds project create_component clear extend drain name value id kind role depth open'.split())
def closure(entries):
    seen={};q=collections.deque((e,None) for e in entries)
    while q:
        n,p=q.popleft()
        if n in seen or n not in fns: continue
        seen[n]=p
        for f,l,b in fns[n]:
            for m in re.finditer(r'(?:self|world|context|ctx\.world|visual|space|record|node|w|v)\s*\.\s*(\w+)\s*(?:::<[^>]*>)?\(|(?<![\w.])(\w+)\(',b):
                c=m.group(1) or m.group(2)
                if c in STOP or c in seen: continue
                q.append((c,n))
    return seen
# What a component's visual answers the three consumers with, `paint` first.
VISUAL='paint surface_bounds_override descendant_clip_rects descendant_action_effect overlay_connector_box extend_virtual_accessibility_children adjust_accessibility_node project_virtual_accessibility presentation_pivot keeps_floating_overlay'.split()
E={'accessibility':['project_nodes'],
 'hit':['build_hit_entries','rebuilt_hit_entry','plain_hit_origin_of','patch_hit_branch','pinned_hit_entries_under','shift_hit_test_scroll'],
 'extraction':['extract_node_memo','extract_move_memo','keeps_select_menu'],
 'visual':VISUAL}
res={}
for c,e in E.items():
    s=closure(e); L=collections.defaultdict(list)
    for n in s:
        for f,l,b in fns[n]:
            for x in leaves(b): L[x].append(f'{f}:{l} {n}')
    res[c]={'fns':len(s),'leaves':{k:sorted(set(v)) for k,v in sorted(L.items())}}
# Store field -> model cell (e0-read-inventory.md, section 2).
C={}
def c(cell,names):
    for n in names.split(): assert n not in C,n; C[n]=cell
c('Local','nodes.local_layout')
c('Frame','nodes.layout_frame')
c('Tree','nodes.get nodes.contains record.hierarchy.parent record.hierarchy.children record.hierarchy.index_in_parent record.document record.kind tree.live_document_roots')
c('Presence','record.mount tree.detached motion.surface_presence invalidation.inert_nodes')
c('Style','record.inherited_writing record.inherited_orientation record.style.layout record.resolved.0 record.resolved.1 record.resolved_layout nodes.layout_padding overlays_a11y.responsive')
c('Visual','record.style.painter nodes.widget_visual invalidation.painter_overrides nodes.custom_render nodes.overlay_mount nodes.overlay_host')
c('Scroll','nodes.scroll_offset')
c('ScrollArea','nodes.scroll_metrics scroll.content_bounds')
c('Published','nodes.published_layout')
c('Motion','motion.presentation motion.animation_now motion.settled_length_overlays motion.attachments motion.hover_transitions motion.compositor_layer_requests')
c('Viewport','invalidation.document_viewports')
c('Inline','nodes.inline_parent nodes.inline_record')
c('Content',' '.join('nodes.'+x for x in 'accessibility editor glyph_presentation rich_editor_marks rich_text text_completion_view text_content text_drop_indicator text_fold_view text_hover_view text_inlays text_input text_input_presentation text_layouts text_metrics text_natural_width text_node text_presentation text_signature text_viewport_pin empty_state_text modal_text text_snippet_session'.split())+' record.has_text record.interaction text.document_text_selections text.hidden_carets overlays_a11y.disabled_reasons overlays_a11y.labelled_by overlays_a11y.live_regions overlays_a11y.selected')
c('Env','invalidation.high_contrast invalidation.media_env record.paint_text_engine invalidation.style_model invalidation.theme invalidation.theme_state invalidation.framework_strings nodes.node_scope record.palette_epoch text.text_backend input.focused input.focus_from_pointer input.pointer_hover input.pointer_press overlays_a11y.drop_hover')
c('Summary','nodes.any_hidden_accessibility nodes.has_scroll_offsets nodes.records invalidation.clip_visuals invalidation.visual_role_counts invalidation.z_index_nodes motion.closing_surfaces_count tree.detached_mounted nodes.has_custom_render nodes.has_inline_content nodes.has_overlay_mounts nodes.has_text_inputs nodes.has_widget_visuals overlays_a11y.overlay_host_nodes overlays_a11y.select_menus overlays_a11y.triggered_overlays overlays_a11y.sticky_nodes record.space record.depth')
# The graph widgets' own `nodes` field, not the store.
c('Unrelated','nodes.iter')
c('Held','hit_index.hit_test_index')
c('Memo','hit_index.pointer_events_memo invalidation.page_origins invalidation.paint_recordings invalidation.widget_paint_recordings')
c('Ambient','invalidation.geometry_frame invalidation.geometry_read_page invalidation.pending_theme_reads motion.presentation_query_samples hit_index.region_epoch')
allk = sorted({k for v in res.values() for k in v['leaves']})
missing = [k for k in allk if k not in C]
unused = [k for k in C if k not in allk]
for cell in dict.fromkeys(C.values()):
    print('##', cell)
    for k in (k for k in allk if C.get(k) == cell):
        print('  ', ''.join(l if k in v['leaves'] else '-' for l, v in zip('AHEV', res.values())), k)
        if '--sites' in sys.argv:
            for l, v in zip('AHEV', res.values()):
                for site in v['leaves'].get(k, []):
                    print('       ', l, site)
print({c: {'functions': v['fns'], 'reads': len(v['leaves'])} for c, v in res.items()})
print('reads', len(allk), 'unclassified', missing, 'no longer read', unused)
# An entry point that was renamed away must not pass as "no reads".
gone = [n for entries in E.values() for n in entries if n not in fns]
if gone:
    print('missing entry points', gone)
sys.exit(1 if missing or gone else 0)
