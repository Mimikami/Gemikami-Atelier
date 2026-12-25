use crate::rgss_api::RgssVariant;

/// Generates the self-contained Ruby 1.8 / 1.9 / 3.x `OkmRgss` module
/// (zero external gems) with `Graphics.update` frame-lock + bidirectional RPC drain.
pub fn build_bootstrap_script(variant: RgssVariant, dll_path: &str) -> String {
    let dll_escaped = dll_path.replace('\\', "\\\\").replace('\'', "\\'");
    let party_members_expr = match variant {
        RgssVariant::Xp => "$game_party.actors",
        RgssVariant::Vx | RgssVariant::VxAce | RgssVariant::MkxpZ => "$game_party.members",
    };
    let battle_end_stmt = match variant {
        RgssVariant::Xp | RgssVariant::Vx => {
            "$scene.battle_end(code) if $scene && $scene.respond_to?(:battle_end)"
        }
        RgssVariant::VxAce | RgssVariant::MkxpZ => {
            "BattleManager.battle_end(code) if defined?(BattleManager)"
        }
    };
    let in_battle_expr = match variant {
        RgssVariant::Xp | RgssVariant::Vx => "!!($game_temp && $game_temp.in_battle)",
        RgssVariant::VxAce | RgssVariant::MkxpZ => {
            "!!($game_party && $game_party.respond_to?(:in_battle) && $game_party.in_battle)"
        }
    };
    let item_count_expr = match variant {
        RgssVariant::Xp => {
            "kind == 'weapon' ? $game_party.weapon_number(it.id) : (kind == 'armor' ? $game_party.armor_number(it.id) : $game_party.item_number(it.id))"
        }
        RgssVariant::Vx | RgssVariant::VxAce | RgssVariant::MkxpZ => "$game_party.item_number(it)",
    };
    let gain_item_stmt = match variant {
        RgssVariant::Xp => {
            "if kind == 'weapon'; $game_party.gain_weapon(id, delta); elsif kind == 'armor'; $game_party.gain_armor(id, delta); else; $game_party.gain_item(id, delta); end"
        }
        RgssVariant::Vx | RgssVariant::VxAce | RgssVariant::MkxpZ => {
            "pool = kind == 'weapon' ? $data_weapons : (kind == 'armor' ? $data_armors : $data_items); $game_party.gain_item(pool[id], delta) if pool[id]"
        }
    };
    let is_rgss_xp = if variant == RgssVariant::Xp { "true" } else { "false" };
    let is_rgss_vx = if variant == RgssVariant::Vx { "true" } else { "false" };

    format!(
        r#"
module OkmRgss
  @locks = []
  @god_mode = false
  @no_encounter = false
  @flags = {{
    'godMode' => false, 'noEncounter' => false, 'through' => false,
    'menuEnabled' => true, 'saveEnabled' => true, 'formationEnabled' => true,
    'alwaysDash' => false, 'showFollowers' => true, 'fixResourceError' => true
  }}
  @god_settings = {{
    'hpLock' => false, 'hpValue' => 9999, 'hpMax' => true,
    'mpLock' => false, 'mpValue' => 9999, 'mpMax' => true,
    'tpLock' => false, 'tpValue' => 100, 'tpMax' => true
  }}
  @speed_rate = 1
  @move_speed_bonus = 0
  @exp_rate = 1
  @font_size_offset = 0
  @base_fps = (defined?(Graphics) && Graphics.respond_to?(:frame_rate)) ? Graphics.frame_rate : 60
  @trans_enabled = false
  @trans_capture = false
  @trans_max_captured = 2000
  @trans_dict = {{}}
  @trans_num_tpl = {{}}
  @trans_outputs = {{}}
  @trans_staged = nil
  @trans_captured = []
  @trans_captured_set = {{}}
  @trans_last_msg = ''
  @trans_msg_lines = []
  @trans_msg_initial_lines = []
  @trans_last_rendered_msg = nil
  @trans_msg_pending_redraw = false
  @in_instant_redraw = false
  @trans_hits = 0
  @trans_misses = 0
  @trans_hooked = false
  @in_trans = false
  @in_draw_text_ex = 0
  @in_draw_text_ex_translated = 0
  @custom_names_gen = 0
  @custom_names_built_gen = -1
  @custom_names_ga_oid = nil
  @custom_names_data_len = -1
  @custom_names_non_null = -1
  @custom_names_party_len = -1
  @custom_names_ts = 0.0
  @custom_names_map = {{}}
  @orig_font_default = nil
  @cjk_font_name = nil
  @cjk_font_checked = false
  @is_rgss_xp = {is_rgss_xp}
  @is_rgss_vx = {is_rgss_vx}
  @trans_xp_raw_lines = nil
  @trans_xp_choice_start = 0
  @trans_xp_choice_max = 0
  @trans_xp_trailing_nl = false
  @trans_vx_raw_lines = nil
  @trans_vx_choice_start = 0
  @trans_vx_choice_max = 0
  @trans_lookahead_preset = 'balanced'
  @trans_lookahead_depth = 12
  @trans_lookahead_branch_peek = 2
  @trans_preload_scene = false
  @trans_lookahead_queue = []
  @trans_lookahead_dirty = false
  @trans_preload_queue = []
  @trans_preload_reset_pending = false
  @trans_last_preloaded_map_id = nil
  @trans_recent_shown = []

  def self.resolve_cjk_font
    return @cjk_font_name if @cjk_font_checked && @cjk_font_name
    msyh_cn = force_utf8([0x5FAE, 0x8F6F, 0x96C5, 0x9ED1].pack('U*'))
    simhei_cn = force_utf8([0x9ED1, 0x4F53].pack('U*'))
    dengxian_cn = force_utf8([0x7B49, 0x7EBF].pack('U*'))
    simsun_cn = force_utf8([0x5B8B, 0x4F53].pack('U*'))
    cands = [msyh_cn, 'Microsoft YaHei', msyh_cn + ' UI', 'Microsoft YaHei UI', simhei_cn, 'SimHei', dengxian_cn, 'DengXian', simsun_cn, 'SimSun']
    if defined?(Font) && Font.respond_to?(:exist?)
      cands.each do |c|
        ok = false
        begin
          ok = !!Font.exist?(c)
        rescue Exception
          ok = false
        end
        if ok
          @cjk_font_name = c
          @cjk_font_checked = true
          return c
        end
      end
      @cjk_font_checked = true
    end
    if defined?(Font) && Font.respond_to?(:default_name) && Font.default_name.is_a?(Array)
      cands
    else
      'Microsoft YaHei'
    end
  rescue Exception
    'Microsoft YaHei'
  end

  def self.ensure_bitmap_cjk_font(bmp)
    return unless bmp && bmp.respond_to?(:font)
    f = bmp.font
    return unless f && f.respond_to?(:name) && f.respond_to?(:name=)
    if @trans_enabled
      target = resolve_cjk_font
      return unless target
      unless f.instance_variable_defined?(:@okm_orig_fn)
        orig = (f.name.dup rescue f.name)
        f.instance_variable_set(:@okm_orig_fn, orig)
      end
      f.name = target if f.name != target
    elsif f.instance_variable_defined?(:@okm_orig_fn)
      orig = f.instance_variable_get(:@okm_orig_fn)
      f.name = orig if orig && f.name != orig
    end
  rescue Exception
  end

  def self.apply_cjk_font(enable)
    return unless defined?(Font) && Font.respond_to?(:default_name) && Font.respond_to?(:default_name=)
    if enable
      begin
        @orig_font_default = Font.default_name.dup if @orig_font_default.nil? && Font.default_name
      rescue Exception
        @orig_font_default = Font.default_name if @orig_font_default.nil?
      end
      target = resolve_cjk_font
      begin
        Font.default_name = target
      rescue Exception
        begin
          Font.default_name = 'Microsoft YaHei'
        rescue Exception
        end
      end
    elsif !@orig_font_default.nil?
      begin
        Font.default_name = @orig_font_default.dup
      rescue Exception
        begin
          Font.default_name = @orig_font_default
        rescue Exception
        end
      end
    end
  rescue Exception
  end

  def self.single_junk_char?(str)
    cps = utf8_str(str).strip.unpack('U*') rescue []
    return false unless cps.length == 1
    cp = cps[0]
    return true if cp < 0x30 || (cp >= 0x3A && cp <= 0x40) || (cp >= 0x5B && cp <= 0x60) || (cp >= 0x7B && cp <= 0x7F)
    return true if (cp >= 0x2000 && cp <= 0x206F) || (cp >= 0x2500 && cp <= 0x25FF)
    return true if (cp >= 0x3000 && cp <= 0x30FF) || (cp >= 0x31F0 && cp <= 0x31FF)
    return true if (cp >= 0xFF00 && cp <= 0xFF20) || (cp >= 0xFF3B && cp <= 0xFF40) || (cp >= 0xFF5B && cp <= 0xFF9F)
    false
  end

  def self.register_num_template(orig, tr, target_tpl = nil)
    orig = utf8_str(orig).gsub("\r\n", "\n").gsub("\r", "\n")
    tr = utf8_str(tr).gsub("\r\n", "\n").gsub("\r", "\n")
    return unless orig =~ /\d/ && !(orig.strip =~ /\A\d+\z/)
    onums = orig.scan(/\d+/)
    tnums = tr.scan(/\d+/)
    return if onums.empty? || onums.length != tnums.length
    okey = orig.gsub(/\d+/, "\0N\0")
    tval = tr.gsub(/\d+/, "\0N\0")
    (target_tpl || @trans_num_tpl)[okey] = tval
  end

  def self.actor_object_id_safe(actor)
    return 0 unless actor
    aid = (actor.instance_variable_get(:@actor_id).to_i rescue 0)
    return aid if aid > 0
    if actor.respond_to?(:actor_id)
      aid = (actor.actor_id.to_i rescue 0)
      return aid if aid > 0
    end
    if actor.respond_to?(:id) && actor.class != Object
      aid = (actor.id.to_i rescue 0)
      return aid if aid > 0 && aid < 100000
    end
    0
  rescue Exception
    0
  end

  def self.custom_actor_names_map
    return nil unless defined?($game_actors) && $game_actors && defined?($data_actors) && $data_actors.is_a?(Array)
    now = Time.now.to_f
    ga_oid = $game_actors.object_id
    data_arr = ($game_actors.instance_variable_get(:@data) rescue nil)
    data_len = data_arr.is_a?(Array) ? data_arr.length : 0
    non_null = 0
    if data_arr.is_a?(Array)
      data_arr.each {{ |a| non_null += 1 if a }}
    end
    mems = party_members
    party_len = mems.is_a?(Array) ? mems.length : 0
    if @custom_names_ga_oid == ga_oid && @custom_names_built_gen == @custom_names_gen && @custom_names_data_len == data_len && @custom_names_non_null == non_null && @custom_names_party_len == party_len && (now - @custom_names_ts) < 0.5
      return @custom_names_map
    end
    map = {{}}
    inspect_actor = lambda do |actor|
      next unless actor
      aid = actor_object_id_safe(actor)
      next if aid <= 0
      db_actor = $data_actors[aid]
      next unless db_actor
      live_raw = (actor.instance_variable_get(:@name) rescue nil)
      live_raw = (actor.name rescue nil) if !live_raw.is_a?(String) && actor.respond_to?(:name)
      next unless live_raw.is_a?(String)
      live_u8 = utf8_str(live_raw)
      live_trim = live_u8.strip
      next if live_trim.empty?
      db_raw = db_actor.respond_to?(:name) ? (db_actor.name rescue '') : (db_actor.instance_variable_get(:@name) rescue '')
      db_trim = db_raw.is_a?(String) ? utf8_str(db_raw).strip : ''
      if db_trim.empty? || live_trim != db_trim
        map[live_u8] = true
        map[live_trim] = true
      end
    end
    if data_arr.is_a?(Array)
      data_arr.each {{ |a| inspect_actor.call(a) if a }}
    end
    mems.each {{ |a| inspect_actor.call(a) if a }} if mems.is_a?(Array)
    @custom_names_ga_oid = ga_oid
    @custom_names_built_gen = @custom_names_gen
    @custom_names_data_len = data_len
    @custom_names_non_null = non_null
    @custom_names_party_len = party_len
    @custom_names_ts = now
    @custom_names_map = map
    map
  rescue Exception
    nil
  end

  def self.custom_actor_name?(key)
    return false unless key.is_a?(String) && !key.empty?
    m = custom_actor_names_map
    return false unless m
    return true if m[key]
    tr = key.strip
    !tr.empty? && !!m[tr]
  rescue Exception
    false
  end

  def self.actor_id_customized?(aid)
    id = aid.to_i
    return false if id <= 0
    return false unless defined?($data_actors) && $data_actors.is_a?(Array) && $data_actors[id]
    db_raw = $data_actors[id].respond_to?(:name) ? ($data_actors[id].name rescue '') : ''
    db_trim = db_raw.is_a?(String) ? utf8_str(db_raw).strip : ''
    return true if db_trim.empty?
    return false unless defined?($game_actors) && $game_actors
    data_arr = ($game_actors.instance_variable_get(:@data) rescue nil)
    actor = data_arr.is_a?(Array) ? data_arr[id] : nil
    return false unless actor
    live_raw = (actor.instance_variable_get(:@name) rescue nil)
    live_raw = (actor.name rescue nil) if !live_raw.is_a?(String) && actor.respond_to?(:name)
    return false unless live_raw.is_a?(String)
    live_trim = utf8_str(live_raw).strip
    !live_trim.empty? && live_trim != db_trim
  rescue Exception
    false
  end

  def self.has_translatable_chars?(s)
    return false unless s.is_a?(String) && !s.empty?
    return true if s =~ /[A-Za-z]/
    cps = (s.unpack('U*') rescue [])
    cps.any? {{ |cp| (cp >= 0x00C0 && cp <= 0x024F) || (cp >= 0x0400 && cp <= 0x04FF) || cp >= 0x3040 }}
  rescue Exception
    false
  end

  def self.has_translatable_text_outside_escapes?(raw)
    return false unless raw.is_a?(String) && !raw.empty?
    s = utf8_str(raw)
    s = s.gsub(/(?:\\|\x1b)([A-Za-z_]+)(\[[^\]]*\]|<[^>]*>)/) do |m|
      cmd = ($1 || '').downcase
      arg = $2 || ''
      if arg[0, 1] == '<' || cmd == 'name' || cmd == 'ruby' || cmd == 'rb' || cmd == 'r'
        inner = arg.length >= 2 ? arg[1, arg.length - 2] : ''
        inner_clean = inner.gsub(/(?:\\|\x1b)[A-Za-z_]+\[[^\]]*\]/, '')
        has_translatable_chars?(inner_clean) ? (' ' + inner_clean + ' ') : ''
      else
        ''
      end
    end
    s = s.gsub(/(?:\\|\x1b)[nrgG.!|^<>{{}}$@\\]/, '')
    has_translatable_chars?(s)
  rescue Exception
    true
  end

  def self.known_translated_output?(norm)
    return false unless norm.is_a?(String) && !norm.empty?
    return true if @trans_outputs && @trans_outputs[norm]
    if norm.include?("\n") && @trans_outputs
      lines = norm.split("\n")
      non_empty = 0
      lines.each do |ln|
        next if ln.strip.empty?
        non_empty += 1
        return false unless @trans_outputs[ln]
      end
      return non_empty > 0
    end
    false
  rescue Exception
    false
  end

  def self.has_any_translated_output_line?(norm)
    return false unless norm.is_a?(String) && norm.include?("\n") && @trans_outputs
    norm.split("\n").each do |ln|
      next if ln.strip.empty?
      return true if @trans_outputs[ln] && !(@trans_dict && @trans_dict[ln])
    end
    false
  rescue Exception
    false
  end

  def self.translate_str(raw, ctx = 'rgss')
    return raw unless @trans_enabled && raw.is_a?(String)
    key = utf8_str(raw).gsub("\r\n", "\n").gsub("\r", "\n")
    tr = key.strip
    return raw if tr.empty? || tr =~ /\A\d+\z/ || @trans_outputs[key] || single_junk_char?(key)
    return raw if custom_actor_name?(key)
    hit = @trans_dict[key]
    if hit && !hit.empty?
      @trans_hits += 1
      record_recent_shown(key, hit) if ctx == 'Game_Message'
      return hit
    end
    if key =~ /\d/
      okey = key.gsub(/\d+/, "\0N\0")
      tpl = @trans_num_tpl[okey]
      if tpl && !tpl.empty?
        nums = key.scan(/\d+/)
        idx = 0
        out = tpl.gsub("\0N\0") {{ nums[idx] ? (v = nums[idx]; idx += 1; v) : '' }}
        @trans_outputs[out] = true
        @trans_hits += 1
        record_recent_shown(key, out) if ctx == 'Game_Message'
        return out
      end
    end
    @trans_misses += 1
    if @trans_capture && @trans_captured.length < @trans_max_captured && !@trans_captured_set[key]
      @trans_captured_set[key] = true
      @trans_captured << {{ 'original' => key, 'context' => ctx }}
    end
    raw
  rescue Exception
    raw
  end

  def self.record_recent_shown(orig, translated)
    return unless orig.is_a?(String) && translated.is_a?(String)
    ot = orig.strip
    tt = translated.strip
    return if ot.empty? || tt.empty? || ot == tt
    if !@trans_recent_shown.empty? && @trans_recent_shown[-1]['original'] == orig
      @trans_recent_shown[-1]['translated'] = translated
      return
    end
    @trans_recent_shown << {{ 'original' => orig, 'translated' => translated }}
    @trans_recent_shown.shift while @trans_recent_shown.length > 3
  rescue Exception
  end

  def self.untranslated_lookahead_candidate?(raw)
    return false unless raw.is_a?(String)
    key = utf8_str(raw).gsub("\r\n", "\n").gsub("\r", "\n")
    tr = key.strip
    return false if tr.empty? || tr =~ /\A\d+\z/ || @trans_outputs[key] || single_junk_char?(key)
    return false if custom_actor_name?(key)
    hit = @trans_dict[key]
    return false if hit && !hit.empty?
    if key =~ /\d/
      okey = key.gsub(/\d+/, "\0N\0")
      tpl = @trans_num_tpl[okey]
      return false if tpl && !tpl.empty?
    end
    true
  rescue Exception
    false
  end

  def self.apply_lookahead_config(p, prev_enabled = nil, prev_capture = nil)
    was_la_active = !!(prev_enabled.nil? ? @trans_enabled : prev_enabled) && !!(prev_capture.nil? ? @trans_capture : prev_capture) && @trans_lookahead_depth > 0
    was_pre_active = !!(prev_enabled.nil? ? @trans_enabled : prev_enabled) && !!(prev_capture.nil? ? @trans_capture : prev_capture) && @trans_preload_scene
    if p['lookaheadPreset'].is_a?(String)
      pr = p['lookaheadPreset']
      if pr == 'off' || pr == 'light' || pr == 'balanced' || pr == 'aggressive'
        @trans_lookahead_preset = pr
        @trans_lookahead_depth = (pr == 'off' ? 0 : (pr == 'light' ? 5 : (pr == 'aggressive' ? 25 : 12)))
        @trans_lookahead_branch_peek = (pr == 'balanced' ? 2 : (pr == 'aggressive' ? 3 : 0))
      end
    end
    if p.key?('lookaheadDepth') && !p['lookaheadDepth'].nil?
      d = p['lookaheadDepth'].to_i
      d = 0 if d < 0
      d = 50 if d > 50
      @trans_lookahead_depth = d
    end
    if p.key?('lookaheadBranchPeek') && !p['lookaheadBranchPeek'].nil?
      bp = p['lookaheadBranchPeek'].to_i
      bp = 0 if bp < 0
      bp = 10 if bp > 10
      @trans_lookahead_branch_peek = bp
    end
    prev_preload = @trans_preload_scene
    @trans_preload_scene = !!p['preloadScene'] if p.key?('preloadScene')
    if !@trans_enabled || !@trans_capture || @trans_lookahead_depth <= 0
      if was_la_active || !@trans_lookahead_queue.empty?
        @trans_lookahead_queue = []
        @trans_lookahead_dirty = true
      end
    end
    if !@trans_enabled || !@trans_capture || !@trans_preload_scene
      if was_pre_active || !@trans_preload_queue.empty?
        @trans_preload_queue = []
        @trans_preload_reset_pending = true
      end
      @trans_last_preloaded_map_id = nil
    elsif !prev_preload && @trans_preload_scene
      maybe_preload_current_map(true)
    end
  rescue Exception
  end

  def self.rgss_message_busy_non_fiber?
    return false if defined?(Fiber)
    if !defined?(Game_Message) && defined?($game_temp) && $game_temp
      return true if $game_temp.respond_to?(:message_text) && !$game_temp.message_text.nil?
      return true if $game_temp.respond_to?(:message_waiting) && $game_temp.message_waiting
    elsif defined?($game_message) && $game_message
      return true if $game_message.respond_to?(:busy) && $game_message.busy
      return true if $game_message.respond_to?(:busy?) && $game_message.busy?
    end
    false
  rescue Exception
    false
  end

  def self.prune_captured_lines(lines)
    return unless lines.is_a?(Array) && !lines.empty? && !@trans_captured.empty?
    drop = {{}}
    lines.each {{ |ln| drop[utf8_str(ln).gsub("\r\n", "\n").gsub("\r", "\n")] = true if ln.is_a?(String) }}
    @trans_captured.delete_if do |it|
      orig = it.is_a?(Hash) ? it['original'] : nil
      if orig && drop[orig]
        @trans_captured_set.delete(orig)
        true
      else
        false
      end
    end
  rescue Exception
  end

  def self.fit_lines_to_count(lines, target_count)
    return lines if target_count <= 0 || lines.length == target_count
    if lines.length < target_count
      res = lines.dup
      res << '' while res.length < target_count
      return res
    end
    head = lines[0, target_count - 1] || []
    tail = lines[(target_count - 1)..-1] || []
    head + [tail.join(' ')]
  end

  def self.rgss_cmd_is_xp_text_header?(pr)
    @is_rgss_xp || (pr.length == 1 && pr[0].is_a?(String))
  end

  def self.rgss_list_has_narrative_or_flow?(list, from_idx, to_idx)
    k = from_idx
    while k < to_idx && k < list.length
      c = list[k]
      if c && c.respond_to?(:code)
        cd = c.code.to_i
        if cd == 101 || cd == 401 || cd == 102 || cd == 105 || cd == 405 || cd == 115 || cd == 117 || cd == 119 || cd == 201 || cd == 353 || cd == 354
          return true
        end
      end
      k += 1
    end
    false
  end

  def self.walk_rgss_event_list(list, start_idx, list_key, max_lines, base_dist, branch_peek, hops_left, visited, steps, out, out_seen, stop_at_indent)
    return 0 unless list.is_a?(Array) && max_lines > 0
    push_item = lambda do |raw, ctx, dist|
      next unless raw.is_a?(String)
      key = utf8_str(raw).gsub("\r\n", "\n").gsub("\r", "\n")
      next unless untranslated_lookahead_candidate?(key) && !out_seen[key]
      out_seen[key] = true
      out << {{ 'original' => key, 'context' => ctx, 'distance' => dist }}
    end
    lines_collected = 0
    i = start_idx
    while i >= 0 && i < list.length && lines_collected < max_lines
      steps[0] += 1
      break if steps[0] > 600
      vkey = list_key + ':' + i.to_s
      break if visited[vkey]
      visited[vkey] = true
      cmd = list[i]
      unless cmd && cmd.respond_to?(:code)
        i += 1
        next
      end
      code = cmd.code.to_i
      indent = cmd.respond_to?(:indent) ? cmd.indent.to_i : 0
      pr = (cmd.respond_to?(:parameters) && cmd.parameters.is_a?(Array)) ? cmd.parameters : []
      if stop_at_indent >= 0
        break if indent < stop_at_indent
        if indent == stop_at_indent && (code == 402 || code == 403 || code == 404 || code == 411 || code == 412)
          break
        end
      end
      # Walking forward out of an already-taken Choice/If branch: skip untaken sibling branches.
      if code == 402 || code == 403
        skip_end = -1
        sc404 = i + 1
        while sc404 < list.length
          c404 = list[sc404]
          if c404 && c404.respond_to?(:code)
            ind404 = c404.respond_to?(:indent) ? c404.indent.to_i : 0
            break if ind404 < indent
            if ind404 == indent && c404.code.to_i == 404
              skip_end = sc404
              break
            end
          end
          sc404 += 1
        end
        i = (skip_end >= 0 ? skip_end + 1 : i + 1)
        next
      elsif code == 411
        skip_end = -1
        sc412 = i + 1
        while sc412 < list.length
          c412 = list[sc412]
          if c412 && c412.respond_to?(:code)
            ind412 = c412.respond_to?(:indent) ? c412.indent.to_i : 0
            break if ind412 < indent
            if ind412 == indent && c412.code.to_i == 412
              skip_end = sc412
              break
            end
          end
          sc412 += 1
        end
        i = (skip_end >= 0 ? skip_end + 1 : i + 1)
        next
      end
      if code == 101
        msg_lines = []
        if rgss_cmd_is_xp_text_header?(pr)
          msg_lines << utf8_str(pr[0]) if pr[0].is_a?(String)
        elsif pr.length >= 5 && pr[4].is_a?(String) && !pr[4].strip.empty?
          push_item.call(pr[4], 'speaker', base_dist + lines_collected + 1)
        end
        j1 = i + 1
        while j1 < list.length && list[j1] && list[j1].respond_to?(:code) && list[j1].code.to_i == 401
          lp = (list[j1].respond_to?(:parameters) && list[j1].parameters.is_a?(Array)) ? list[j1].parameters : []
          msg_lines << utf8_str(lp[0]) if lp[0].is_a?(String)
          j1 += 1
        end
        unless msg_lines.empty?
          lines_collected += 1
          push_item.call(msg_lines.join("\n"), 'Game_Message', base_dist + lines_collected)
        end
        i = j1
        next
      elsif code == 401
        orphan = []
        j2 = i
        while j2 < list.length && list[j2] && list[j2].respond_to?(:code) && list[j2].code.to_i == 401
          lp = (list[j2].respond_to?(:parameters) && list[j2].parameters.is_a?(Array)) ? list[j2].parameters : []
          orphan << utf8_str(lp[0]) if lp[0].is_a?(String)
          j2 += 1
        end
        unless orphan.empty?
          lines_collected += 1
          push_item.call(orphan.join("\n"), 'Game_Message', base_dist + lines_collected)
        end
        i = j2
        next
      elsif code == 105 || code == 405
        slines = []
        j3 = (code == 105 ? i + 1 : i)
        while j3 < list.length && list[j3] && list[j3].respond_to?(:code) && list[j3].code.to_i == 405
          sp = (list[j3].respond_to?(:parameters) && list[j3].parameters.is_a?(Array)) ? list[j3].parameters : []
          slines << utf8_str(sp[0]) if sp[0].is_a?(String)
          j3 += 1
        end
        unless slines.empty?
          lines_collected += 1
          push_item.call(slines.join("\n"), 'Game_Message', base_dist + lines_collected)
        end
        i = (j3 > i ? j3 : i + 1)
        next
      elsif code == 102
        choices = pr[0].is_a?(Array) ? pr[0] : []
        cdist = base_dist + lines_collected + 1
        choices.each {{ |ch| push_item.call(ch, 'choice', cdist) if ch.is_a?(String) }}
        lines_collected += 1 unless choices.empty?
        if branch_peek > 0 && hops_left > 0
          branch_starts = []
          scan = i + 1
          while scan < list.length
            sc = list[scan]
            if sc && sc.respond_to?(:code)
              sc_ind = sc.respond_to?(:indent) ? sc.indent.to_i : 0
              break if sc_ind < indent
              if sc_ind == indent
                sc_code = sc.code.to_i
                if sc_code == 402 || sc_code == 403
                  branch_starts << (scan + 1)
                elsif sc_code == 404
                  break
                end
              end
            end
            scan += 1
          end
          branch_starts.each do |bstart|
            walk_rgss_event_list(list, bstart, list_key, branch_peek, base_dist + lines_collected, 0, hops_left - 1, visited.dup, steps, out, out_seen, indent)
          end
        end
        break
      elsif code == 111
        else_idx = -1
        end_idx = -1
        scan_if = i + 1
        while scan_if < list.length
          sif = list[scan_if]
          if sif && sif.respond_to?(:code)
            sif_ind = sif.respond_to?(:indent) ? sif.indent.to_i : 0
            break if sif_ind < indent
            if sif_ind == indent
              sif_code = sif.code.to_i
              if sif_code == 411 && else_idx == -1
                else_idx = scan_if
              elsif sif_code == 412
                end_idx = scan_if
                break
              end
            end
          end
          scan_if += 1
        end
        block_end = end_idx >= 0 ? end_idx : list.length
        unless rgss_list_has_narrative_or_flow?(list, i + 1, block_end)
          i = (end_idx >= 0 ? end_idx + 1 : i + 1)
          next
        end
        if branch_peek > 0 && hops_left > 0
          walk_rgss_event_list(list, i + 1, list_key, branch_peek, base_dist + lines_collected, 0, hops_left - 1, visited.dup, steps, out, out_seen, indent)
          if else_idx >= 0
            walk_rgss_event_list(list, else_idx + 1, list_key, branch_peek, base_dist + lines_collected, 0, hops_left - 1, visited.dup, steps, out, out_seen, indent)
          elsif end_idx >= 0
            walk_rgss_event_list(list, end_idx + 1, list_key, branch_peek, base_dist + lines_collected, 0, hops_left - 1, visited.dup, steps, out, out_seen, stop_at_indent)
          end
        end
        break
      elsif code == 117
        ce_id = pr[0].to_i
        ce = (defined?($data_common_events) && $data_common_events.is_a?(Array)) ? $data_common_events[ce_id] : nil
        if ce && ce.respond_to?(:list) && ce.list.is_a?(Array) && hops_left > 0
          lines_collected += walk_rgss_event_list(ce.list, 0, 'ce:' + ce_id.to_s, max_lines - lines_collected, base_dist + lines_collected, branch_peek, hops_left - 1, visited, steps, out, out_seen, -1)
        end
        i += 1
        next
      elsif code == 119
        lbl_name = pr[0].is_a?(String) ? pr[0] : ''
        lbl_target = -1
        if !lbl_name.empty? && hops_left > 0
          li = 0
          while li < list.length
            lc = list[li]
            if lc && lc.respond_to?(:code) && lc.code.to_i == 118 && lc.respond_to?(:parameters) && lc.parameters.is_a?(Array) && lc.parameters[0] == lbl_name
              lbl_target = li
              break
            end
            li += 1
          end
        end
        if lbl_target >= 0
          hops_left -= 1
          i = lbl_target + 1
          next
        end
        break
      elsif code == 115 || code == 201 || code == 353 || code == 354
        break
      elsif code == 0 && indent == 0
        break
      end
      i += 1
    end
    lines_collected
  rescue Exception
    0
  end

  def self.capture_rgss_lookahead(interp, mode = :after_current)
    return unless @trans_enabled && @trans_capture && @trans_lookahead_depth > 0 && interp
    list = interp.instance_variable_get(:@list)
    idx = interp.instance_variable_get(:@index)
    return unless list.is_a?(Array) && idx.is_a?(Integer)
    start_idx = if mode == :at_current
                  idx
                elsif mode == :after_current_101
                  j = idx + 1
                  while j < list.length && list[j] && list[j].respond_to?(:code) && list[j].code.to_i == 401
                    j += 1
                  end
                  j
                else
                  idx + 1
                end
    out = []
    out_seen = {{}}
    visited = {{}}
    steps = [0]
    ev_id = (interp.instance_variable_get(:@event_id).to_i rescue 0)
    depth_id = (interp.instance_variable_get(:@depth).to_i rescue 0)
    list_key = 'ev:' + ev_id.to_s + ':' + depth_id.to_s
    walk_rgss_event_list(list, start_idx, list_key, @trans_lookahead_depth, 0, @trans_lookahead_branch_peek, 8, visited, steps, out, out_seen, -1)
    @trans_lookahead_queue = out
    @trans_lookahead_dirty = true
  rescue Exception
  end

  def self.maybe_preload_current_map(force = false)
    return unless @trans_enabled && @trans_capture && @trans_preload_scene
    return unless defined?($game_map) && $game_map && $game_map.respond_to?(:map_id)
    mid = $game_map.map_id.to_i
    return if mid <= 0
    prev_mid = @trans_last_preloaded_map_id
    return if !force && prev_mid == mid
    @trans_last_preloaded_map_id = mid
    if !force && !prev_mid.nil? && prev_mid != mid
      @trans_recent_shown = []
    end
    items = []
    seen = {{}}
    max_preload = 300
    push_pre = lambda do |raw, ctx|
      next if items.length >= max_preload || !raw.is_a?(String)
      key = utf8_str(raw).gsub("\r\n", "\n").gsub("\r", "\n")
      next unless untranslated_lookahead_candidate?(key) && !seen[key]
      seen[key] = true
      items << {{ 'original' => key, 'context' => ctx }}
    end
    if $game_map.respond_to?(:display_name)
      dn = ($game_map.display_name rescue '')
      push_pre.call(dn, 'MapCurrent.display_name') if dn.is_a?(String) && !dn.empty?
    end
    scan_cmds = lambda do |cmds|
      next unless cmds.is_a?(Array)
      ci = 0
      while ci < cmds.length && items.length < max_preload
        c = cmds[ci]
        if c && c.respond_to?(:code)
          cd = c.code.to_i
          pr = (c.respond_to?(:parameters) && c.parameters.is_a?(Array)) ? c.parameters : []
          if cd == 101
            lines = []
            if rgss_cmd_is_xp_text_header?(pr)
              lines << utf8_str(pr[0]) if pr[0].is_a?(String)
            elsif pr.length >= 5 && pr[4].is_a?(String) && !pr[4].strip.empty?
              push_pre.call(pr[4], 'speaker')
            end
            j1 = ci + 1
            while j1 < cmds.length && cmds[j1] && cmds[j1].respond_to?(:code) && cmds[j1].code.to_i == 401
              lp = (cmds[j1].respond_to?(:parameters) && cmds[j1].parameters.is_a?(Array)) ? cmds[j1].parameters : []
              lines << utf8_str(lp[0]) if lp[0].is_a?(String)
              j1 += 1
            end
            push_pre.call(lines.join("\n"), 'Game_Message') unless lines.empty?
            ci = j1
            next
          elsif cd == 401
            lines = []
            while ci < cmds.length && cmds[ci] && cmds[ci].respond_to?(:code) && cmds[ci].code.to_i == 401
              lp = (cmds[ci].respond_to?(:parameters) && cmds[ci].parameters.is_a?(Array)) ? cmds[ci].parameters : []
              lines << utf8_str(lp[0]) if lp[0].is_a?(String)
              ci += 1
            end
            push_pre.call(lines.join("\n"), 'Game_Message') unless lines.empty?
            next
          elsif cd == 102 && pr[0].is_a?(Array)
            pr[0].each {{ |ch| push_pre.call(ch, 'choice') if ch.is_a?(String) }}
          elsif cd == 405
            slines = []
            while ci < cmds.length && cmds[ci] && cmds[ci].respond_to?(:code) && cmds[ci].code.to_i == 405
              sp = (cmds[ci].respond_to?(:parameters) && cmds[ci].parameters.is_a?(Array)) ? cmds[ci].parameters : []
              slines << utf8_str(sp[0]) if sp[0].is_a?(String)
              ci += 1
            end
            push_pre.call(slines.join("\n"), 'Game_Message') unless slines.empty?
            next
          end
        end
        ci += 1
      end
    end
    ev_scanned = false
    if $game_map.respond_to?(:events) && $game_map.events.is_a?(Hash)
      $game_map.events.each do |_eid, gev|
        break if items.length >= max_preload
        next unless gev
        raw_ev = gev.instance_variable_get(:@event)
        if raw_ev && raw_ev.respond_to?(:pages) && raw_ev.pages.is_a?(Array)
          ev_scanned = true
          raw_ev.pages.each {{ |pg| scan_cmds.call(pg.list) if pg && pg.respond_to?(:list) }}
        end
      end
    end
    if !ev_scanned && Kernel.respond_to?(:load_data)
      ['rvdata2', 'rvdata', 'rxdata'].each do |ext_name|
        m_data = (load_data(sprintf('Data/Map%03d.%s', mid, ext_name)) rescue nil)
        if m_data && m_data.respond_to?(:events) && m_data.events.is_a?(Hash)
          m_data.events.each do |_eid, ev|
            break if items.length >= max_preload
            if ev && ev.respond_to?(:pages) && ev.pages.is_a?(Array)
              ev.pages.each {{ |pg| scan_cmds.call(pg.list) if pg && pg.respond_to?(:list) }}
            end
          end
          break
        end
      end
    end
    @trans_preload_queue = items
    @trans_preload_reset_pending = true
  rescue Exception
  end

  def self.translate_xp_message_text(raw_mt, lookup_only = false)
    return nil unless raw_mt.is_a?(String) && !raw_mt.empty?
    norm = utf8_str(raw_mt).gsub("\r\n", "\n").gsub("\r", "\n")
    return nil if @trans_outputs[norm]
    trailing_nl = (norm[-1, 1] == "\n")
    lines = norm.split("\n", -1)
    lines.pop if trailing_nl
    c_max = (defined?($game_temp) && $game_temp && $game_temp.respond_to?(:choice_max)) ? $game_temp.choice_max.to_i : 0
    c_start = (defined?($game_temp) && $game_temp && $game_temp.respond_to?(:choice_start)) ? $game_temp.choice_start.to_i : lines.length
    c_start = lines.length if c_max <= 0 || c_start > lines.length
    unless lookup_only
      @trans_xp_raw_lines = lines.dup
      @trans_xp_choice_start = c_start
      @trans_xp_choice_max = c_max
      @trans_xp_trailing_nl = trailing_nl
      @trans_msg_lines = (lines[0, c_start] || []).dup
    end
    build_xp_translated_text(lines, c_start, c_max, trailing_nl, lookup_only)
  rescue Exception
    nil
  end

  def self.build_xp_translated_text(lines, c_start, c_max, trailing_nl, lookup_only)
    dlg_lines = lines[0, c_start] || []
    choice_lines = c_max > 0 ? (lines[c_start, c_max] || []) : []
    tail_lines = c_max > 0 ? (lines[(c_start + c_max)..-1] || []) : []
    out_dlg = nil
    changed = false
    if dlg_lines.length > 1
      joined = dlg_lines.join("\n")
      jhit = lookup_only ? lookup_translation_only(joined) : @trans_dict[joined]
      if jhit && !jhit.empty?
        @trans_hits += 1 unless lookup_only
        record_recent_shown(joined, jhit)
        split_tr = jhit.split("\n", -1)
        out_dlg = c_max > 0 ? fit_lines_to_count(split_tr, dlg_lines.length) : split_tr
        changed = true
      elsif !lookup_only
        # Check if per-line glossary already covers the lines; otherwise capture cohesive joined block
        per_line_hits = dlg_lines.map {{ |ln| lookup_translation_only(ln) }}
        if per_line_hits.any? {{ |h| h && !h.empty? }}
          out_dlg = []
          li = 0
          while li < dlg_lines.length
            if per_line_hits[li] && !per_line_hits[li].empty?
              changed = true
              out_dlg << (c_max > 0 ? per_line_hits[li].gsub("\n", ' ') : per_line_hits[li])
            else
              out_dlg << dlg_lines[li]
            end
            li += 1
          end
        else
          tr_joined = translate_str(joined, 'Game_Message')
          if tr_joined && !tr_joined.empty? && tr_joined != joined
            split_tr = tr_joined.split("\n", -1)
            out_dlg = c_max > 0 ? fit_lines_to_count(split_tr, dlg_lines.length) : split_tr
            changed = true
          else
            out_dlg = dlg_lines
          end
        end
      end
    end
    if out_dlg.nil?
      out_dlg = dlg_lines.map do |ln|
        tr = lookup_only ? lookup_translation_only(ln) : translate_str(ln, 'Game_Message')
        if tr && !tr.empty? && tr != ln
          changed = true
          c_max > 0 ? tr.gsub("\n", ' ') : tr
        else
          ln
        end
      end
    end
    out_choices = choice_lines.map do |cln|
      tr = lookup_only ? lookup_translation_only(cln) : translate_str(cln, 'choice')
      if tr && !tr.empty? && tr != cln
        changed = true
        tr.gsub("\n", ' ')
      else
        cln
      end
    end
    return nil unless changed
    final_mt = (out_dlg + out_choices + tail_lines).join("\n")
    final_mt += "\n" if trailing_nl
    @trans_outputs[final_mt] = true
    final_mt
  end

  def self.build_vx_translated_lines(raw_lines, c_start, c_max, lookup_only)
    dlg_lines = raw_lines[0, c_start] || []
    choice_lines = c_max > 0 ? (raw_lines[c_start, c_max] || []) : []
    tail_lines = c_max > 0 ? (raw_lines[(c_start + c_max)..-1] || []) : []
    out_dlg = nil
    changed = false
    if dlg_lines.length > 1
      joined = dlg_lines.map {{ |l| l.gsub("\r\n", "\n").gsub("\r", "\n") }}.join("\n")
      jhit = lookup_only ? lookup_translation_only(joined) : @trans_dict[joined]
      if jhit && !jhit.empty?
        @trans_hits += 1 unless lookup_only
        record_recent_shown(joined, jhit)
        split_tr = jhit.split("\n", -1)
        out_dlg = c_max > 0 ? fit_lines_to_count(split_tr, dlg_lines.length) : split_tr
        changed = true
      elsif !lookup_only
        per_line_hits = dlg_lines.map {{ |ln| lookup_translation_only(ln) }}
        if per_line_hits.any? {{ |h| h && !h.empty? }}
          out_dlg = []
          li = 0
          while li < dlg_lines.length
            if per_line_hits[li] && !per_line_hits[li].empty?
              changed = true
              out_dlg << (c_max > 0 ? per_line_hits[li].gsub("\n", ' ') : per_line_hits[li])
            else
              out_dlg << dlg_lines[li]
            end
            li += 1
          end
        else
          tr_j = translate_str(joined, 'Game_Message')
          if tr_j && !tr_j.empty? && tr_j != joined
            split_tr = tr_j.split("\n", -1)
            out_dlg = c_max > 0 ? fit_lines_to_count(split_tr, dlg_lines.length) : split_tr
            changed = true
          else
            out_dlg = dlg_lines
          end
        end
      end
    end
    if out_dlg.nil?
      out_dlg = dlg_lines.map do |ln|
        tr = lookup_only ? lookup_translation_only(ln) : translate_str(ln, 'Game_Message')
        if tr && !tr.empty? && tr != ln
          changed = true
          c_max > 0 ? tr.gsub("\n", ' ') : tr
        else
          ln
        end
      end
    end
    out_choices = choice_lines.map do |cln|
      tr = lookup_only ? lookup_translation_only(cln) : translate_str(cln, 'choice')
      if tr && !tr.empty? && tr != cln
        changed = true
        tr.gsub("\n", ' ')
      else
        cln
      end
    end
    return nil unless changed
    final_lines = out_dlg + out_choices + tail_lines
    final_lines.each {{ |sl| @trans_outputs[sl] = true if sl.is_a?(String) && !sl.empty? }}
    final_lines
  end

  def self.reset_msg_tracking
    @trans_msg_lines = []
    @trans_msg_initial_lines = []
    @trans_last_rendered_msg = nil
    @trans_msg_pending_redraw = false
    @trans_last_msg = ''
    @trans_xp_raw_lines = nil
    @trans_xp_choice_start = 0
    @trans_xp_choice_max = 0
    @trans_xp_trailing_nl = false
    @trans_vx_raw_lines = nil
    @trans_vx_choice_start = 0
    @trans_vx_choice_max = 0
  end

  def self.lookup_translation_only(raw)
    return nil unless raw.is_a?(String)
    key = utf8_str(raw).gsub("\r\n", "\n").gsub("\r", "\n")
    tr = key.strip
    return nil if tr.empty? || tr =~ /\A\d+\z/ || @trans_outputs[key] || single_junk_char?(key)
    return nil if custom_actor_name?(key)
    hit = @trans_dict[key]
    return hit if hit && !hit.empty?
    if key =~ /\d/
      okey = key.gsub(/\d+/, "\0N\0")
      tpl = @trans_num_tpl[okey]
      if tpl && !tpl.empty?
        nums = key.scan(/\d+/)
        idx = 0
        out = tpl.gsub("\0N\0") {{ nums[idx] ? (v = nums[idx]; idx += 1; v) : '' }}
        @trans_outputs[out] = true
        return out
      end
    end
    nil
  end

  def self.resolve_message_translation
    lines = @trans_msg_lines
    if (!lines || lines.empty?) && defined?($game_message) && $game_message && $game_message.respond_to?(:texts) && $game_message.texts.is_a?(Array) && !$game_message.texts.empty?
      lines = $game_message.texts.map {{ |t| utf8_str(t) }}
    end
    if (!lines || lines.empty?) && @trans_last_msg && !@trans_last_msg.empty?
      lines = [@trans_last_msg]
    end
    return nil if !lines || lines.empty?
    joined = lines.map {{ |l| utf8_str(l).gsub("\r\n", "\n").gsub("\r", "\n") }}.join("\n")
    full_hit = lookup_translation_only(joined)
    return full_hit if full_hit && !full_hit.empty?
    changed = false
    out_lines = lines.map do |l|
      tr = lookup_translation_only(l)
      if tr && !tr.empty?
        changed = true
        tr
      else
        utf8_str(l)
      end
    end
    changed ? out_lines.join("\n") : nil
  rescue Exception
    nil
  end

  def self.redraw_message_window(w, force_now = false)
    return unless w && w.respond_to?(:contents) && w.contents
    if !defined?(Game_Message) && defined?($game_temp) && $game_temp && $game_temp.respond_to?(:message_text) && $game_temp.message_text.is_a?(String) && @trans_xp_raw_lines && !@trans_xp_raw_lines.empty?
      xp_tr = build_xp_translated_text(@trans_xp_raw_lines, @trans_xp_choice_start, @trans_xp_choice_max, @trans_xp_trailing_nl, true)
      if xp_tr && !xp_tr.empty? && xp_tr != @trans_last_rendered_msg
        @trans_last_rendered_msg = xp_tr.dup
        $game_temp.message_text = xp_tr.dup
        prev_in = @in_trans
        @in_trans = true
        begin
          w.refresh rescue nil
        ensure
          @in_trans = prev_in
        end
      end
      return
    end
    tr_m = if defined?(Game_Message) && !Game_Message.method_defined?(:add) && @trans_vx_raw_lines && !@trans_vx_raw_lines.empty?
             vx_res = build_vx_translated_lines(@trans_vx_raw_lines, @trans_vx_choice_start, @trans_vx_choice_max, true)
             if vx_res
               disp_lines = []
               vli = 0
               while vli < vx_res.length
                 if @trans_vx_choice_max > 0 && vli >= @trans_vx_choice_start && vli < (@trans_vx_choice_start + @trans_vx_choice_max)
                   disp_lines << ('    ' + vx_res[vli])
                 else
                   disp_lines << vx_res[vli]
                 end
                 vli += 1
               end
               disp_lines.join("\n")
             else
               nil
             end
           else
             resolve_message_translation
           end
    return if tr_m.nil? || tr_m.empty?
    init_m = @trans_msg_initial_lines ? @trans_msg_initial_lines.join("\n") : ''
    return if tr_m == @trans_last_rendered_msg || (@trans_last_rendered_msg.nil? && !init_m.empty? && tr_m == init_m)
    unless force_now
      fib = w.instance_variable_get(:@fiber)
      is_paused = w.respond_to?(:pause) && w.pause
      sub_active = false
      [:@choice_window, :@number_window, :@item_window].each do |siv|
        sw = w.instance_variable_get(siv)
        if sw && sw.respond_to?(:active) && sw.active
          sub_active = true
          break
        end
      end
      if fib && !is_paused && !sub_active
        @trans_msg_pending_redraw = true
        return
      end
      vx_text = w.instance_variable_get(:@text)
      if !fib && vx_text.is_a?(String) && !vx_text.empty? && !is_paused
        @trans_msg_pending_redraw = true
        return
      end
    end
    was_p = w.respond_to?(:pause) ? w.pause : false
    has_sf = w.instance_variable_defined?(:@show_fast)
    has_lsf = w.instance_variable_defined?(:@line_show_fast)
    has_ps = w.instance_variable_defined?(:@pause_skip)
    was_sf = has_sf ? w.instance_variable_get(:@show_fast) : nil
    was_lsf = has_lsf ? w.instance_variable_get(:@line_show_fast) : nil
    was_ps = has_ps ? w.instance_variable_get(:@pause_skip) : nil
    prev_instant = @in_instant_redraw
    @in_instant_redraw = true
    begin
      w.instance_variable_set(:@show_fast, true) if has_sf
      w.instance_variable_set(:@line_show_fast, true) if has_lsf
      w.instance_variable_set(:@pause_skip, true) if has_ps
      w.contents.clear
      ensure_bitmap_cjk_font(w.contents)
      if defined?($game_message) && $game_message && $game_message.respond_to?(:face_name)
        fn = $game_message.face_name
        if fn && !fn.empty? && w.respond_to?(:draw_face)
          fi = $game_message.respond_to?(:face_index) ? $game_message.face_index.to_i : 0
          w.draw_face(fn, fi, 0, 0) rescue nil
        end
      end
      start_x = if w.respond_to?(:new_line_x)
                  (w.new_line_x.to_i rescue 0)
                elsif defined?($game_message) && $game_message && $game_message.respond_to?(:face_name) && !$game_message.face_name.to_s.empty?
                  112
                else
                  0
                end
      if w.respond_to?(:draw_text_ex)
        w.draw_text_ex(start_x, 0, tr_m)
      elsif w.contents.respond_to?(:draw_text)
        lh = w.respond_to?(:line_height) ? (w.line_height.to_i rescue 24) : 24
        lh = 24 if lh <= 0
        y = 0
        tr_m.split("\n").each do |line|
          w.contents.draw_text(start_x, y, [w.contents.width - start_x, 1].max, lh, line)
          y += lh
        end
      end
      @trans_last_rendered_msg = tr_m
      @trans_msg_pending_redraw = false
    rescue Exception
    ensure
      @in_instant_redraw = prev_instant
      w.instance_variable_set(:@show_fast, was_sf) if has_sf
      w.instance_variable_set(:@line_show_fast, was_lsf) if has_lsf
      w.instance_variable_set(:@pause_skip, was_ps) if has_ps
      w.pause = was_p if w.respond_to?(:pause=)
    end
  end

  def self.refresh_single_window(w)
    return unless w && w.respond_to?(:visible) && w.visible
    return if w.respond_to?(:openness) && w.openness <= 0
    ensure_bitmap_cjk_font(w.contents) if w.respond_to?(:contents) && w.contents
    if defined?(Window_Message) && w.is_a?(Window_Message)
      redraw_message_window(w, false)
      [:@choice_window, :@gold_window, :@number_window, :@item_window].each do |siv|
        sub = w.instance_variable_get(siv)
        next unless sub && sub.respond_to?(:visible) && sub.visible
        next if sub.respond_to?(:openness) && sub.openness <= 0
        ensure_bitmap_cjk_font(sub.contents) if sub.respond_to?(:contents) && sub.contents
        if siv == :@choice_window && sub.respond_to?(:update_placement)
          sub.update_placement rescue nil
        end
        sub.refresh rescue nil
      end
    elsif w.respond_to?(:refresh)
      w.refresh rescue nil
    end
  end

  def self.refresh_open_windows
    return unless @trans_enabled
    sc = (defined?(SceneManager) && SceneManager.respond_to?(:scene) && SceneManager.scene) || (defined?($scene) ? $scene : nil)
    return unless sc
    sc.instance_variables.each do |iv|
      val = sc.instance_variable_get(iv)
      if val.is_a?(Array)
        val.each {{ |item| refresh_single_window(item) }}
      else
        refresh_single_window(val)
      end
    end
  rescue Exception
  end

  def self.install_translation_hooks
    hooked_any = false
    if defined?(Bitmap) && Bitmap.method_defined?(:draw_text) && !Bitmap.method_defined?(:okm_orig_draw_text)
      Bitmap.class_eval do
        alias_method :okm_orig_draw_text, :draw_text
        def draw_text(*args)
          if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && OkmRgss.instance_variable_get(:@in_draw_text_ex).to_i <= 0
            s_idx = args[0].is_a?(Rect) ? 1 : (args.length >= 5 ? 4 : -1)
            if s_idx >= 0 && args[s_idx].is_a?(String)
              OkmRgss.instance_variable_set(:@in_trans, true)
              begin
                args[s_idx] = OkmRgss.translate_str(args[s_idx], 'Bitmap.draw_text')
              ensure
                OkmRgss.instance_variable_set(:@in_trans, false)
              end
            end
          end
          OkmRgss.ensure_bitmap_cjk_font(self)
          okm_orig_draw_text(*args)
        end
      end
      if Bitmap.method_defined?(:text_size) && !Bitmap.method_defined?(:okm_orig_text_size)
        Bitmap.class_eval do
          alias_method :okm_orig_text_size, :text_size
          def text_size(*args)
            OkmRgss.ensure_bitmap_cjk_font(self)
            okm_orig_text_size(*args)
          end
        end
      end
      hooked_any = true
    end
    if defined?(Game_Actor)
      if Game_Actor.method_defined?(:name=) && !Game_Actor.method_defined?(:okm_orig_name_eq)
        Game_Actor.class_eval do
          alias_method :okm_orig_name_eq, :name=
          def name=(val)
            res = okm_orig_name_eq(val)
            OkmRgss.instance_variable_set(:@custom_names_gen, OkmRgss.instance_variable_get(:@custom_names_gen).to_i + 1)
            res
          end
        end
        hooked_any = true
      end
      if Game_Actor.method_defined?(:setup) && !Game_Actor.method_defined?(:okm_orig_actor_setup)
        Game_Actor.class_eval do
          alias_method :okm_orig_actor_setup, :setup
          def setup(*args)
            res = okm_orig_actor_setup(*args)
            OkmRgss.instance_variable_set(:@custom_names_gen, OkmRgss.instance_variable_get(:@custom_names_gen).to_i + 1)
            res
          end
        end
        hooked_any = true
      end
    end
    if defined?(Window_Base)
      if Window_Base.method_defined?(:actor_name) && !Window_Base.method_defined?(:okm_orig_actor_name)
        Window_Base.class_eval do
          alias_method :okm_orig_actor_name, :actor_name
          def actor_name(n)
            res = okm_orig_actor_name(n)
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && res.is_a?(String) && !res.empty?
              unless OkmRgss.actor_id_customized?(n) || OkmRgss.custom_actor_name?(OkmRgss.utf8_str(res))
                OkmRgss.instance_variable_set(:@in_trans, true)
                begin
                  res = OkmRgss.translate_str(res, 'Window_Base.actor_name')
                ensure
                  OkmRgss.instance_variable_set(:@in_trans, false)
                end
              end
            end
            res
          end
        end
        hooked_any = true
      end
      if Window_Base.method_defined?(:party_member_name) && !Window_Base.method_defined?(:okm_orig_party_member_name)
        Window_Base.class_eval do
          alias_method :okm_orig_party_member_name, :party_member_name
          def party_member_name(n)
            res = okm_orig_party_member_name(n)
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && res.is_a?(String) && !res.empty?
              mems = OkmRgss.party_members
              mem = (mems.is_a?(Array) && n.to_i >= 1) ? mems[n.to_i - 1] : nil
              mid = OkmRgss.actor_object_id_safe(mem)
              unless (mid > 0 && OkmRgss.actor_id_customized?(mid)) || OkmRgss.custom_actor_name?(OkmRgss.utf8_str(res))
                OkmRgss.instance_variable_set(:@in_trans, true)
                begin
                  res = OkmRgss.translate_str(res, 'Window_Base.party_member_name')
                ensure
                  OkmRgss.instance_variable_set(:@in_trans, false)
                end
              end
            end
            res
          end
        end
        hooked_any = true
      end
      if Window_Base.method_defined?(:draw_text) && !Window_Base.method_defined?(:okm_orig_wb_draw_text)
        Window_Base.class_eval do
          alias_method :okm_orig_wb_draw_text, :draw_text
          def draw_text(*args)
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && OkmRgss.instance_variable_get(:@in_draw_text_ex).to_i <= 0
              s_idx = args[0].is_a?(Rect) ? 1 : (args.length >= 5 ? 4 : -1)
              if s_idx >= 0 && args[s_idx].is_a?(String)
                OkmRgss.instance_variable_set(:@in_trans, true)
                begin
                  args[s_idx] = OkmRgss.translate_str(args[s_idx], 'Window_Base.draw_text')
                ensure
                  OkmRgss.instance_variable_set(:@in_trans, false)
                end
              end
            end
            okm_orig_wb_draw_text(*args)
          end
        end
        hooked_any = true
      end
      if Window_Base.method_defined?(:draw_text_ex) && !Window_Base.method_defined?(:okm_orig_draw_text_ex)
        Window_Base.class_eval do
          alias_method :okm_orig_draw_text_ex, :draw_text_ex
          def draw_text_ex(*args)
            was_tr = false
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && args.length >= 3 && args[2].is_a?(String)
              raw_ex = args[2]
              norm_ex = OkmRgss.utf8_str(raw_ex).gsub("\r\n", "\n").gsub("\r", "\n")
              outputs = OkmRgss.instance_variable_get(:@trans_outputs)
              was_tr = !!(outputs && outputs[norm_ex])
              unless was_tr
                OkmRgss.instance_variable_set(:@in_trans, true)
                begin
                  args[2] = OkmRgss.translate_str(args[2], 'Window_Base.draw_text_ex')
                ensure
                  OkmRgss.instance_variable_set(:@in_trans, false)
                end
                was_tr = (args[2] != raw_ex)
              end
            end
            cur_ex = OkmRgss.instance_variable_get(:@in_draw_text_ex).to_i
            cur_tr = OkmRgss.instance_variable_get(:@in_draw_text_ex_translated).to_i
            OkmRgss.instance_variable_set(:@in_draw_text_ex, cur_ex + 1)
            OkmRgss.instance_variable_set(:@in_draw_text_ex_translated, cur_tr + 1) if was_tr
            begin
              okm_orig_draw_text_ex(*args)
            ensure
              OkmRgss.instance_variable_set(:@in_draw_text_ex_translated, cur_tr) if was_tr
              OkmRgss.instance_variable_set(:@in_draw_text_ex, cur_ex)
            end
          end
        end
        hooked_any = true
      end
      if Window_Base.method_defined?(:convert_escape_characters) && !Window_Base.method_defined?(:okm_orig_convert_escape_characters)
        Window_Base.class_eval do
          alias_method :okm_orig_convert_escape_characters, :convert_escape_characters
          def convert_escape_characters(text)
            raw_in = text
            norm_in = raw_in.is_a?(String) ? OkmRgss.utf8_str(raw_in).gsub("\r\n", "\n").gsub("\r", "\n") : ''
            outputs = OkmRgss.instance_variable_get(:@trans_outputs)
            in_ex = OkmRgss.instance_variable_get(:@in_draw_text_ex).to_i > 0
            pre_translated = !norm_in.empty? && (OkmRgss.known_translated_output?(norm_in) || (in_ex && OkmRgss.instance_variable_get(:@in_draw_text_ex_translated).to_i > 0))
            partial_multi = !pre_translated && OkmRgss.has_any_translated_output_line?(norm_in)
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && !in_ex && !pre_translated && !partial_multi && text.is_a?(String)
              OkmRgss.instance_variable_set(:@in_trans, true)
              begin
                text = OkmRgss.translate_str(text, 'Window_Base.escape')
              ensure
                OkmRgss.instance_variable_set(:@in_trans, false)
              end
              pre_translated = (text != raw_in)
            end
            out = okm_orig_convert_escape_characters(text)
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && out.is_a?(String)
              norm_out = OkmRgss.utf8_str(out).gsub("\r\n", "\n").gsub("\r", "\n")
              if norm_out != norm_in
                if pre_translated
                  outputs[norm_out] = true if outputs && !norm_out.empty?
                elsif partial_multi
                  OkmRgss.instance_variable_set(:@in_trans, true)
                  begin
                    hit = OkmRgss.lookup_translation_only(out)
                    out = hit if hit && !hit.empty?
                  ensure
                    OkmRgss.instance_variable_set(:@in_trans, false)
                  end
                elsif !(outputs && outputs[norm_out])
                  OkmRgss.instance_variable_set(:@in_trans, true)
                  begin
                    if OkmRgss.has_translatable_text_outside_escapes?(norm_in)
                      hit = OkmRgss.lookup_translation_only(out)
                      out = hit if hit && !hit.empty?
                    else
                      out = OkmRgss.translate_str(out, 'Window_Base.escape_expanded')
                    end
                  ensure
                    OkmRgss.instance_variable_set(:@in_trans, false)
                  end
                end
              end
            end
            out
          end
        end
        hooked_any = true
      end
    end
    if defined?(Window_Message)
      if Window_Message.method_defined?(:wait_for_one_character) && !Window_Message.method_defined?(:okm_orig_wait_for_one_character)
        Window_Message.class_eval do
          alias_method :okm_orig_wait_for_one_character, :wait_for_one_character
          def wait_for_one_character
            return if OkmRgss.instance_variable_get(:@in_instant_redraw)
            okm_orig_wait_for_one_character
          end
        end
        hooked_any = true
      end
      if Window_Message.method_defined?(:wait) && !Window_Message.method_defined?(:okm_orig_msg_wait)
        Window_Message.class_eval do
          alias_method :okm_orig_msg_wait, :wait
          def wait(duration)
            return if OkmRgss.instance_variable_get(:@in_instant_redraw)
            okm_orig_msg_wait(duration)
          end
        end
        hooked_any = true
      end
      if Window_Message.method_defined?(:new_page) && !Window_Message.method_defined?(:okm_orig_new_page)
        Window_Message.class_eval do
          alias_method :okm_orig_new_page, :new_page
          def new_page(*args)
            return if OkmRgss.instance_variable_get(:@in_instant_redraw)
            okm_orig_new_page(*args)
          end
        end
        hooked_any = true
      end
      if Window_Message.method_defined?(:input_pause) && !Window_Message.method_defined?(:okm_orig_input_pause)
        Window_Message.class_eval do
          alias_method :okm_orig_input_pause, :input_pause
          def input_pause
            return if OkmRgss.instance_variable_get(:@in_instant_redraw)
            if OkmRgss.instance_variable_get(:@trans_msg_pending_redraw)
              OkmRgss.redraw_message_window(self, true)
            end
            okm_orig_input_pause
          end
        end
        hooked_any = true
      end
      if Window_Message.method_defined?(:input_choice) && !Window_Message.method_defined?(:okm_orig_input_choice)
        Window_Message.class_eval do
          alias_method :okm_orig_input_choice, :input_choice
          def input_choice
            return if OkmRgss.instance_variable_get(:@in_instant_redraw)
            if OkmRgss.instance_variable_get(:@trans_msg_pending_redraw)
              OkmRgss.redraw_message_window(self, true)
            end
            okm_orig_input_choice
          end
        end
        hooked_any = true
      end
      if Window_Message.method_defined?(:input_number) && !Window_Message.method_defined?(:okm_orig_input_number)
        Window_Message.class_eval do
          alias_method :okm_orig_input_number, :input_number
          def input_number
            return if OkmRgss.instance_variable_get(:@in_instant_redraw)
            if OkmRgss.instance_variable_get(:@trans_msg_pending_redraw)
              OkmRgss.redraw_message_window(self, true)
            end
            okm_orig_input_number
          end
        end
        hooked_any = true
      end
      if Window_Message.method_defined?(:input_item) && !Window_Message.method_defined?(:okm_orig_input_item)
        Window_Message.class_eval do
          alias_method :okm_orig_input_item, :input_item
          def input_item
            return if OkmRgss.instance_variable_get(:@in_instant_redraw)
            if OkmRgss.instance_variable_get(:@trans_msg_pending_redraw)
              OkmRgss.redraw_message_window(self, true)
            end
            okm_orig_input_item
          end
        end
        hooked_any = true
      end
      # RPG Maker XP (RGSS1): Window_Message#refresh reads $game_temp.message_text and draws 1 char at a time
      if !defined?(Game_Message) && Window_Message.method_defined?(:refresh) && !Window_Message.method_defined?(:okm_orig_xp_wm_refresh)
        Window_Message.class_eval do
          alias_method :okm_orig_xp_wm_refresh, :refresh
          def refresh
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && defined?($game_temp) && $game_temp && $game_temp.respond_to?(:message_text) && $game_temp.message_text.is_a?(String)
              OkmRgss.instance_variable_set(:@in_trans, true)
              begin
                tr_xp = OkmRgss.translate_xp_message_text($game_temp.message_text, false)
                if tr_xp && !tr_xp.empty?
                  # Stock XP refresh mutates $game_temp.message_text in place via slice!; dup both copies.
                  OkmRgss.instance_variable_set(:@trans_last_rendered_msg, tr_xp.dup)
                  $game_temp.message_text = tr_xp.dup
                end
              ensure
                OkmRgss.instance_variable_set(:@in_trans, false)
              end
            end
            okm_orig_xp_wm_refresh
          end
        end
        hooked_any = true
      end
      if !defined?(Game_Message) && Window_Message.method_defined?(:terminate_message) && !Window_Message.method_defined?(:okm_orig_xp_wm_terminate)
        Window_Message.class_eval do
          alias_method :okm_orig_xp_wm_terminate, :terminate_message
          def terminate_message
            OkmRgss.reset_msg_tracking
            okm_orig_xp_wm_terminate
          end
        end
        hooked_any = true
      end
      # RPG Maker VX (RGSS2): Game_Message lacks #add; choices live inside $game_message.texts[choice_start, choice_max]
      if defined?(Game_Message) && !Game_Message.method_defined?(:add) && Window_Message.method_defined?(:start_message) && !Window_Message.method_defined?(:okm_orig_vx_start_message)
        Window_Message.class_eval do
          alias_method :okm_orig_vx_start_message, :start_message
          def start_message
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && defined?($game_message) && $game_message
              OkmRgss.reset_msg_tracking
              OkmRgss.instance_variable_set(:@in_trans, true)
              begin
                if $game_message.respond_to?(:texts) && $game_message.texts.is_a?(Array) && !$game_message.texts.empty?
                  raw_lines = $game_message.texts.map {{ |t| OkmRgss.utf8_str(t) }}
                  c_max = $game_message.respond_to?(:choice_max) ? $game_message.choice_max.to_i : 0
                  c_start = $game_message.respond_to?(:choice_start) ? $game_message.choice_start.to_i : raw_lines.length
                  c_start = raw_lines.length if c_max <= 0 || c_start > raw_lines.length
                  OkmRgss.instance_variable_set(:@trans_vx_raw_lines, raw_lines.dup)
                  OkmRgss.instance_variable_set(:@trans_vx_choice_start, c_start)
                  OkmRgss.instance_variable_set(:@trans_vx_choice_max, c_max)
                  OkmRgss.instance_variable_set(:@trans_msg_lines, (raw_lines[0, c_start] || []).dup)
                  OkmRgss.instance_variable_set(:@trans_last_msg, (raw_lines[c_start - 1] || raw_lines[-1] || ''))
                  vx_tr = OkmRgss.build_vx_translated_lines(raw_lines, c_start, c_max, false)
                  if vx_tr && !vx_tr.empty?
                    $game_message.texts.replace(vx_tr)
                  end
                  init_disp = []
                  ili = 0
                  while ili < $game_message.texts.length
                    s_line = OkmRgss.utf8_str($game_message.texts[ili])
                    init_disp << ((c_max > 0 && ili >= c_start && ili < (c_start + c_max)) ? ('    ' + s_line) : s_line)
                    ili += 1
                  end
                  OkmRgss.instance_variable_set(:@trans_msg_initial_lines, init_disp)
                end
                if $game_message.respond_to?(:choices) && $game_message.choices.is_a?(Array) && !$game_message.choices.empty?
                  $game_message.choices.replace($game_message.choices.map {{ |ch| OkmRgss.translate_str(ch, 'choice') }})
                end
              ensure
                OkmRgss.instance_variable_set(:@in_trans, false)
              end
            end
            okm_orig_vx_start_message
          end
        end
        hooked_any = true
      end
      if defined?(Game_Message) && !Game_Message.method_defined?(:add) && Window_Message.method_defined?(:convert_special_characters) && !Window_Message.method_defined?(:okm_orig_vx_convert_special)
        Window_Message.class_eval do
          alias_method :okm_orig_vx_convert_special, :convert_special_characters
          def convert_special_characters
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans)
              txt_iv = self.instance_variable_get(:@text)
              if txt_iv.is_a?(String) && !txt_iv.empty?
                norm_iv = OkmRgss.utf8_str(txt_iv).gsub("\r\n", "\n").gsub("\r", "\n")
                outputs = OkmRgss.instance_variable_get(:@trans_outputs)
                unless outputs && outputs[norm_iv]
                  OkmRgss.instance_variable_set(:@in_trans, true)
                  begin
                    tr_iv = OkmRgss.lookup_translation_only(norm_iv)
                    self.instance_variable_set(:@text, tr_iv) if tr_iv && !tr_iv.empty?
                  ensure
                    OkmRgss.instance_variable_set(:@in_trans, false)
                  end
                end
              end
            end
            okm_orig_vx_convert_special
          end
        end
        hooked_any = true
      end
    end
    if defined?(Game_Message)
      if Game_Message.method_defined?(:clear) && !Game_Message.method_defined?(:okm_orig_gm_clear)
        Game_Message.class_eval do
          alias_method :okm_orig_gm_clear, :clear
          def clear
            OkmRgss.reset_msg_tracking
            okm_orig_gm_clear
          end
        end
        hooked_any = true
      end
      if Game_Message.method_defined?(:add) && !Game_Message.method_defined?(:okm_orig_add)
        Game_Message.class_eval do
          alias_method :okm_orig_add, :add
          def add(text)
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans) && text.is_a?(String)
              if self.respond_to?(:texts) && self.texts.is_a?(Array) && self.texts.empty?
                OkmRgss.reset_msg_tracking
              end
              raw_u8 = OkmRgss.utf8_str(text)
              OkmRgss.instance_variable_get(:@trans_msg_lines) << raw_u8
              OkmRgss.instance_variable_set(:@trans_last_msg, raw_u8)
              OkmRgss.instance_variable_set(:@in_trans, true)
              begin
                text = OkmRgss.translate_str(text, 'Game_Message')
              ensure
                OkmRgss.instance_variable_set(:@in_trans, false)
              end
              OkmRgss.instance_variable_get(:@trans_msg_initial_lines) << OkmRgss.utf8_str(text)
            end
            okm_orig_add(text)
          end
        end
        hooked_any = true
      end
      if Game_Message.method_defined?(:all_text) && !Game_Message.method_defined?(:okm_orig_all_text)
        Game_Message.class_eval do
          alias_method :okm_orig_all_text, :all_text
          def all_text
            if OkmRgss.instance_variable_get(:@trans_enabled) && !OkmRgss.instance_variable_get(:@in_trans)
              raw_lines = OkmRgss.instance_variable_get(:@trans_msg_lines)
              if raw_lines.is_a?(Array) && raw_lines.length > 1
                joined = raw_lines.map {{ |l| OkmRgss.utf8_str(l).gsub("\r\n", "\n").gsub("\r", "\n") }}.join("\n")
                full_hit = OkmRgss.instance_variable_get(:@trans_dict)[joined]
                if full_hit && !full_hit.empty?
                  OkmRgss.prune_captured_lines(raw_lines)
                  OkmRgss.instance_variable_get(:@trans_outputs)[full_hit] = true
                  if OkmRgss.instance_variable_get(:@trans_last_rendered_msg) != full_hit
                    OkmRgss.instance_variable_set(:@trans_hits, OkmRgss.instance_variable_get(:@trans_hits) + 1)
                    OkmRgss.instance_variable_set(:@trans_last_rendered_msg, full_hit)
                  end
                  OkmRgss.record_recent_shown(joined, full_hit)
                  return full_hit
                end
              end
            end
            okm_orig_all_text
          end
        end
        hooked_any = true
      end
    end
    # Interpreter lookahead hooks for VX / VXAce / mkxp-z (Game_Interpreter) and XP (Interpreter)
    interp_cls = if defined?(Game_Interpreter)
                   Game_Interpreter
                 elsif defined?(Interpreter)
                   Interpreter
                 else
                   nil
                 end
    if interp_cls
      if interp_cls.method_defined?(:command_101) && !interp_cls.method_defined?(:okm_orig_cmd_101)
        interp_cls.class_eval do
          alias_method :okm_orig_cmd_101, :command_101
          def command_101(*args)
            unless OkmRgss.rgss_message_busy_non_fiber?
              OkmRgss.capture_rgss_lookahead(self, :after_current_101)
            end
            okm_orig_cmd_101(*args)
          end
        end
        hooked_any = true
      end
      if interp_cls.method_defined?(:command_102) && !interp_cls.method_defined?(:okm_orig_cmd_102)
        interp_cls.class_eval do
          alias_method :okm_orig_cmd_102, :command_102
          def command_102(*args)
            unless OkmRgss.rgss_message_busy_non_fiber?
              OkmRgss.capture_rgss_lookahead(self, :at_current)
            end
            okm_orig_cmd_102(*args)
          end
        end
        hooked_any = true
      end
    end
    if defined?(Game_Map) && Game_Map.method_defined?(:setup) && !Game_Map.method_defined?(:okm_orig_gm_setup)
      Game_Map.class_eval do
        alias_method :okm_orig_gm_setup, :setup
        def setup(*args)
          res = okm_orig_gm_setup(*args)
          OkmRgss.maybe_preload_current_map(false)
          res
        end
      end
      hooked_any = true
    end
    @trans_hooked = true if hooked_any
  rescue Exception
  end
  @started = Time.now
  @dll_path = '{dll_escaped}'
  @reply_api = nil
  @title_api = nil
  @title_pair_api = nil
  @get_title_api = nil
  @orig_window_title = nil
  @last_window_title = nil
  @title_sync_tick = 0
  if defined?(Win32API) && !@dll_path.empty?
    begin
      @reply_api = Win32API.new(@dll_path, 'okm_rgss_reply_win32', 'llpl', 'l')
    rescue Exception
      @reply_api = nil
    end
    begin
      @title_api = Win32API.new(@dll_path, 'okm_rgss_set_title_win32', 'pl', 'l')
    rescue Exception
      @title_api = nil
    end
    begin
      @title_pair_api = Win32API.new(@dll_path, 'okm_rgss_set_title_pair_win32', 'plpl', 'l')
    rescue Exception
      @title_pair_api = nil
    end
    begin
      @get_title_api = Win32API.new(@dll_path, 'okm_rgss_get_title_win32', 'pl', 'l')
    rescue Exception
      @get_title_api = nil
    end
  end

  def self.read_live_window_title
    return nil unless @get_title_api
    buf = "\0" * 512
    n = @get_title_api.call(buf, 512).to_i
    return nil if n <= 0
    s = force_utf8(buf[0, n]).strip
    s.empty? ? nil : s
  rescue Exception
    nil
  end

  def self.sync_window_title
    if @orig_window_title.nil? && defined?($data_system) && $data_system && $data_system.respond_to?(:game_title)
      gt = utf8_str($data_system.game_title.to_s).strip
      @orig_window_title = gt unless gt.empty?
    end
    if @orig_window_title.nil?
      lt = read_live_window_title
      @orig_window_title = lt if lt && !lt.empty?
    end
    return unless @orig_window_title && !@orig_window_title.empty? && (@title_pair_api || @title_api)
    desired = @trans_enabled ? translate_str(@orig_window_title, 'System.game_title') : @orig_window_title
    desired = utf8_str(desired)
    orig_for_pair = @orig_window_title
    if @trans_enabled && desired == @orig_window_title
      lt = read_live_window_title
      if lt && !lt.empty? && lt != @orig_window_title
        tr_lt = lookup_translation_only(lt)
        if tr_lt && !tr_lt.empty?
          orig_for_pair = lt
          desired = utf8_str(tr_lt)
        end
      end
    end
    if !desired.empty?
      blen = desired.respond_to?(:bytesize) ? desired.bytesize : desired.length
      rc = if @title_pair_api
             olen = orig_for_pair.respond_to?(:bytesize) ? orig_for_pair.bytesize : orig_for_pair.length
             @title_pair_api.call(orig_for_pair, olen, desired, blen).to_i
           else
             @title_api.call(desired, blen).to_i
           end
      @last_window_title = desired if rc != 0
    end
  rescue Exception
  end

  def self.send_reply(tid, ok_flag, payload)
    s = payload.to_s
    if @reply_api
      blen = s.respond_to?(:bytesize) ? s.bytesize : s.length
      @reply_api.call(tid.to_i, ok_flag.to_i, s, blen)
    elsif respond_to?(:okm_reply_rpc, true) || Kernel.respond_to?(:okm_reply_rpc, true)
      okm_reply_rpc(tid.to_i, ok_flag.to_i, s)
    end
  end

  def self.dispatch_hex(tid, method, hex_params)
    begin
      params_json = [hex_params.to_s].pack('H*')
      params_json = force_utf8(params_json)
      res = handle_rpc(method.to_s, params_json)
      send_reply(tid, 1, res)
    rescue Exception => err
      begin
        send_reply(tid, 0, err.class.to_s + ': ' + err.to_s)
      rescue Exception
      end
    end
  end

  def self.force_utf8(s)
    return s unless s.is_a?(String) && s.respond_to?(:force_encoding)
    begin
      t = s.frozen? ? s.dup : s
      t.force_encoding('UTF-8')
      t
    rescue Exception
      s
    end
  end

  def self.utf8_str(s)
    str = s.to_s
    if str.respond_to?(:encode)
      begin
        return str.encode('UTF-8')
      rescue Exception
        return force_utf8(str)
      end
    end
    str
  end

  def self.json_escape(s)
    utf8_str(s).gsub('\\') {{ '\\\\' }}.gsub('"', '\\"').gsub("\n", '\\n').gsub("\r", '\\r').gsub("\t", '\\t')
  end

  def self.mhp_of(b)
    return 1 unless b
    b.respond_to?(:mhp) ? b.mhp.to_i : (b.respond_to?(:maxhp) ? b.maxhp.to_i : 1)
  end

  def self.mmp_of(b)
    return 0 unless b
    b.respond_to?(:mmp) ? b.mmp.to_i : (b.respond_to?(:maxmp) ? b.maxmp.to_i : (b.respond_to?(:maxsp) ? b.maxsp.to_i : 0))
  end

  def self.mp_of(b)
    return 0 unless b
    b.respond_to?(:mp) ? b.mp.to_i : (b.respond_to?(:sp) ? b.sp.to_i : 0)
  end

  def self.set_mp(b, v)
    return unless b
    if b.respond_to?(:mp=)
      b.mp = v
    elsif b.respond_to?(:sp=)
      b.sp = v
    end
  end

  def self.stat_of(b, *syms)
    return 0 unless b
    syms.each do |sym|
      return b.send(sym).to_i if b.respond_to?(sym)
    end
    0
  end

  def self.map_infos
    return $data_mapinfos if defined?($data_mapinfos) && $data_mapinfos.is_a?(Hash)
    return @map_infos_cache if @map_infos_cache.is_a?(Hash)
    @map_infos_cache = {{}}
    ['Data/MapInfos.rvdata2', 'Data/MapInfos.rvdata', 'Data/MapInfos.rxdata'].each do |fp|
      begin
        if respond_to?(:load_data) && File.exist?(fp)
          @map_infos_cache = load_data(fp) || {{}}
          break
        end
      rescue Exception
      end
    end
    @map_infos_cache
  end

  def self.map_name_of(mid)
    mi = map_infos[mid]
    mi && mi.respond_to?(:name) ? mi.name.to_s : ('Map #' + mid.to_s)
  end

  def self.to_json(obj)
    case obj
    when NilClass then "null"
    when TrueClass then "true"
    when FalseClass then "false"
    when Numeric then obj.to_s
    when String then '"' + json_escape(obj) + '"'
    when Array then '[' + obj.map {{ |v| to_json(v) }}.join(',') + ']'
    when Hash
      '{{' + obj.map {{ |k, v| '"' + json_escape(k) + '":' + to_json(v) }}.join(',') + '}}'
    else
      '"' + json_escape(obj.to_s) + '"'
    end
  end

  # Clean recursive-descent JSON parser compatible with Ruby 1.8 / 1.9 / 3.x
  def self.parse_json(str)
    return {{}} if str.nil? || str.empty?
    val, _ = parse_val(str, 0)
    val.is_a?(Hash) ? val : {{}}
  end

  def self.skip_ws(s, i)
    len = s.length
    while i < len
      c = s[i, 1]
      break unless c == ' ' || c == "\t" || c == "\n" || c == "\r"
      i += 1
    end
    i
  end

  def self.parse_val(s, i)
    i = skip_ws(s, i)
    c = s[i, 1]
    return [nil, i] if c.nil?
    if c == '{{'
      h = {{}}
      i = skip_ws(s, i + 1)
      return [h, i + 1] if s[i, 1] == '}}'
      while i < s.length
        k, i = parse_str(s, i)
        i = skip_ws(s, i)
        i += 1 if s[i, 1] == ':'
        v, i = parse_val(s, i)
        h[k] = v
        i = skip_ws(s, i)
        if s[i, 1] == ','
          i = skip_ws(s, i + 1)
        elsif s[i, 1] == '}}'
          return [h, i + 1]
        else
          break
        end
      end
      return [h, i]
    elsif c == '['
      arr = []
      i = skip_ws(s, i + 1)
      return [arr, i + 1] if s[i, 1] == ']'
      while i < s.length
        v, i = parse_val(s, i)
        arr << v
        i = skip_ws(s, i)
        if s[i, 1] == ','
          i = skip_ws(s, i + 1)
        elsif s[i, 1] == ']'
          return [arr, i + 1]
        else
          break
        end
      end
      return [arr, i]
    elsif c == '"'
      return parse_str(s, i)
    elsif s[i, 4] == 'true'
      return [true, i + 4]
    elsif s[i, 5] == 'false'
      return [false, i + 5]
    elsif s[i, 4] == 'null'
      return [nil, i + 4]
    else
      m = s[i..-1].match(/\A-?\d+(?:\.\d+)?/)
      if m
        raw = m[0]
        num = raw.include?('.') ? raw.to_f : raw.to_i
        return [num, i + raw.length]
      end
      return [nil, i + 1]
    end
  end

  def self.parse_str(s, i)
    i = skip_ws(s, i)
    i += 1 if s[i, 1] == '"'
    out = utf8_str('')
    len = s.length
    while i < len
      c = s[i, 1]
      if c == '"'
        return [utf8_str(out), i + 1]
      elsif c == '\\'
        nxt = s[i + 1, 1]
        case nxt
        when 'n' then out << "\n"
        when 'r' then out << "\r"
        when 't' then out << "\t"
        when 'u'
          hex4 = s[i + 2, 4]
          if hex4 && hex4.length == 4
            ch = force_utf8([hex4.to_i(16)].pack('U'))
            out << ch
            i += 6
            next
          end
          out << 'u'
        else out << nxt.to_s
        end
        i += 2
      else
        out << c
        i += 1
      end
    end
    [utf8_str(out), i]
  end

  def self.party_members
    return [] unless $game_party
    {party_members_expr}
  end

  def self.in_battle?
    {in_battle_expr}
  end

  def self.set_item_count(kind, id, it, target)
    target = [0, target.to_i].max
    return {{ 'count' => 0, 'requested' => target, 'clamped' => (target != 0), 'fallbackUsed' => false }} unless it && $game_party
    cur = {item_count_expr}
    return {{ 'count' => cur, 'requested' => target, 'clamped' => false, 'fallbackUsed' => false }} if cur == target
    fallback_used = false
    delta = target - cur
    begin
      {gain_item_stmt}
    rescue Exception
    end
    after = {item_count_expr}
    if after != target
      container = nil
      if $game_party.respond_to?(:item_container)
        begin
          container = $game_party.item_container(it)
        rescue Exception
          container = nil
        end
      end
      unless container.is_a?(Hash)
        ivar = kind == 'weapon' ? :@weapons : (kind == 'armor' ? :@armors : :@items)
        container = $game_party.instance_variable_get(ivar)
      end
      if container.is_a?(Hash)
        if target <= 0
          container.delete(id)
        else
          container[id] = target
        end
        $game_map.need_refresh = true if $game_map && $game_map.respond_to?(:need_refresh=)
        fallback_used = true
        after = {item_count_expr}
      end
    end
    if after != target
      step = target > after ? 1 : -1
      limit = [(target - after).abs, 200].min
      limit.times do
        prev = after
        delta = step
        begin
          {gain_item_stmt}
        rescue Exception
          break
        end
        after = {item_count_expr}
        break if after == prev
        fallback_used = true
        break if after == target
      end
    end
    {{ 'count' => after, 'requested' => target, 'clamped' => (after != target), 'fallbackUsed' => fallback_used }}
  end

  def self.apply_locks
    if @trans_enabled
      install_translation_hooks
      @title_sync_tick = @title_sync_tick.to_i + 1
      if (@title_sync_tick % 30) == 0
        sync_window_title
      end
    end
    return unless $game_party
    @locks.each do |rule|
      next unless rule['enabled']
      val = rule['value']
      mode = rule['mode'] || 'exact'
      tp = rule['targetPath'] || {{}}
      case rule['targetKind']
      when 'currency'
        cur = $game_party.gold
        v = val.to_i
        nxt = mode == 'exact' ? v : (mode == 'min' ? [cur, v].max : [cur, v].min)
        $game_party.gain_gold(nxt - cur) if nxt != cur
      when 'variable'
        vid = (tp['id'] || rule['id']).to_i
        if val.is_a?(String)
          $game_variables[vid] = val if $game_variables[vid] != val
        else
          cur = $game_variables[vid].to_i
          v = val.to_i
          nxt = mode == 'exact' ? v : (mode == 'min' ? [cur, v].max : [cur, v].min)
          $game_variables[vid] = nxt if nxt != cur
        end
      when 'switch'
        sid = (tp['id'] || rule['id']).to_i
        $game_switches[sid] = !!val
      when 'actorStat'
        aid = tp['actorId'].to_i
        a = $game_actors ? $game_actors[aid] : nil
        if a
          st = tp['stat'] || 'hp'
          v = val.to_i
          if st == 'hp'
            nxt = mode == 'exact' ? v : (mode == 'min' ? [a.hp, v].max : [a.hp, v].min)
            a.hp = nxt if a.hp != nxt
          elsif st == 'mp'
            cur_mp = mp_of(a)
            nxt = mode == 'exact' ? v : (mode == 'min' ? [cur_mp, v].max : [cur_mp, v].min)
            set_mp(a, nxt) if cur_mp != nxt
          elsif st == 'tp' && a.respond_to?(:tp=)
            cur_tp = a.tp.to_i
            nxt = mode == 'exact' ? v : (mode == 'min' ? [cur_tp, v].max : [cur_tp, v].min)
            a.tp = nxt if cur_tp != nxt
          end
        end
      when 'item', 'weapon', 'armor'
        kind = rule['targetKind']
        id = tp['id'].to_i
        pool = kind == 'weapon' ? $data_weapons : (kind == 'armor' ? $data_armors : $data_items)
        it = pool ? pool[id] : nil
        if it
          cur = {item_count_expr}
          v = val.to_i
          nxt = [0, (mode == 'exact' ? v : (mode == 'min' ? [cur, v].max : [cur, v].min))].max
          set_item_count(kind, id, it, nxt) if nxt != cur
        end
      end
    end
    if @god_settings['hpLock'] || @god_settings['mpLock'] || @god_settings['tpLock']
      party_members.each do |a|
        next unless a
        if @god_settings['hpLock']
          thp = @god_settings['hpMax'] ? mhp_of(a) : @god_settings['hpValue'].to_i
          a.hp = thp if a.hp != thp
        end
        if @god_settings['mpLock']
          tmp = @god_settings['mpMax'] ? mmp_of(a) : @god_settings['mpValue'].to_i
          set_mp(a, tmp) if mp_of(a) != tmp
        end
        if @god_settings['tpLock'] && a.respond_to?(:tp=)
          ttp = @god_settings['tpMax'] ? 100 : @god_settings['tpValue'].to_i
          a.tp = ttp if a.tp != ttp
        end
      end
    end
    if @no_encounter && $game_player && $game_player.respond_to?(:make_encounter_count)
      $game_player.instance_variable_set(:@encounter_count, 9999)
    end
    if $game_player
      $game_player.instance_variable_set(:@through, true) if @flags['through']
      if @move_speed_bonus != 0 && $game_player.respond_to?(:move_speed=)
        $game_player.move_speed = [[1, 4 + @move_speed_bonus.to_i].max, 8].min
      end
    end
    if $game_system
      $game_system.menu_disabled = !@flags['menuEnabled'] if $game_system.respond_to?(:menu_disabled=)
      $game_system.save_disabled = !@flags['saveEnabled'] if $game_system.respond_to?(:save_disabled=)
      $game_system.formation_disabled = !@flags['formationEnabled'] if $game_system.respond_to?(:formation_disabled=)
    end
  end

  def self.decode_cmds(list)
    return [] unless list.is_a?(Array)
    out = []
    list[0, 300].each_with_index do |cmd, idx|
      next unless cmd && cmd.code != 0
      out << {{ 'index' => idx, 'code' => cmd.code, 'indent' => cmd.indent.to_i, 'summary' => "Code #{{cmd.code}} #{{cmd.parameters.inspect}}" }}
    end
    out
  end

  def self.handle_rpc(method, params_json)
    p = parse_json(params_json)
    case method
    when 'session.ping'
      return to_json({{ 'uptimeMs' => ((Time.now - @started) * 1000).to_i, 'inBattle' => in_battle? }})
    when 'state.overview'
      return to_json({{
        'currency' => ($game_party ? $game_party.gold : 0),
        'mapId' => ($game_map ? $game_map.map_id : 0),
        'mapName' => ($game_map ? map_name_of($game_map.map_id) : ''),
        'playerX' => ($game_player ? $game_player.x : 0),
        'playerY' => ($game_player ? $game_player.y : 0),
        'sceneName' => ((defined?(SceneManager) && SceneManager.respond_to?(:scene) && SceneManager.scene) ? SceneManager.scene.class.name : ($scene ? $scene.class.name : '')),
        'playTime' => (defined?(Graphics) ? (Graphics.frame_count / [Graphics.frame_rate, 1].max) : 0),
        'playTimeStr' => '',
        'inBattle' => in_battle?,
        'godMode' => @god_mode,
        'noEncounter' => @no_encounter,
        'flags' => @flags,
        'godSettings' => @god_settings,
        'speedRate' => @speed_rate,
        'moveSpeedBonus' => @move_speed_bonus,
        'expRate' => @exp_rate,
        'fontSizeOffset' => @font_size_offset,
        'activeLockCount' => @locks.length
      }})
    when 'rm.setFlags'
      if p['flags'].is_a?(Hash)
        p['flags'].each {{ |k, v| @flags[k] = !!v if @flags.key?(k) }}
        @god_mode = @flags['godMode']
        @no_encounter = @flags['noEncounter']
      end
      if p['godSettings'].is_a?(Hash)
        p['godSettings'].each {{ |k, v| @god_settings[k] = v if @god_settings.key?(k) }}
      end
      if p.key?('speedRate')
        @speed_rate = [[1, p['speedRate'].to_i].max, 8].min
        Graphics.frame_rate = @base_fps * @speed_rate if defined?(Graphics) && Graphics.respond_to?(:frame_rate=)
      end
      @move_speed_bonus = p['moveSpeedBonus'].to_i if p.key?('moveSpeedBonus')
      @exp_rate = p['expRate'].to_f if p.key?('expRate')
      @font_size_offset = p['fontSizeOffset'].to_i if p.key?('fontSizeOffset')
      return to_json({{
        'flags' => @flags, 'godSettings' => @god_settings,
        'speedRate' => @speed_rate, 'moveSpeedBonus' => @move_speed_bonus,
        'expRate' => @exp_rate, 'fontSizeOffset' => @font_size_offset
      }})
    when 'rm.scenePush'
      sc = p['scene'].to_s
      if sc == 'pop' && defined?(SceneManager) && SceneManager.respond_to?(:return)
        SceneManager.return
      elsif defined?(SceneManager)
        cls_map = {{ 'status' => 'Scene_Status', 'equip' => 'Scene_Equip', 'skill' => 'Scene_Skill', 'item' => 'Scene_Item', 'menu' => 'Scene_Menu', 'load' => 'Scene_Load', 'save' => 'Scene_Save', 'debug' => 'Scene_Debug' }}
        cname = cls_map[sc]
        SceneManager.call(Object.const_get(cname)) if cname && Object.const_defined?(cname)
      end
      return to_json({{ 'ok' => true }})
    when 'rm.recovery'
      act = p['action'].to_s
      if act == 'clearPictures' && $game_map && $game_map.respond_to?(:screen)
        $game_map.screen.clear_pictures if $game_map.screen.respond_to?(:clear_pictures)
      elsif act == 'gotoTitle' && defined?(SceneManager) && Object.const_defined?('Scene_Title')
        SceneManager.goto(Scene_Title)
      elsif act == 'gotoMap' && defined?(SceneManager) && Object.const_defined?('Scene_Map')
        SceneManager.goto(Scene_Map)
      elsif act == 'resetBgm' && defined?(Audio)
        Audio.bgm_stop rescue nil
        Audio.bgs_stop rescue nil
      end
      return to_json({{ 'ok' => true }})
    when 'rm.currentEvent'
      return to_json({{ 'active' => false, 'eventId' => 0, 'commands' => [] }})
    when 'currency.set'
      target = [0, p['value'].to_i].max
      $game_party.gain_gold(target - $game_party.gold) if $game_party
      return to_json({{ 'currency' => ($game_party ? $game_party.gold : 0) }})
    when 'inventory.list'
      kind = p['kind'] || 'item'
      owned_only = !!p['ownedOnly']
      q = (p['query'] || '').downcase
      pool = kind == 'weapon' ? $data_weapons : (kind == 'armor' ? $data_armors : $data_items)
      entries = []
      (1...(pool ? pool.length : 0)).each do |i|
        it = pool[i]
        next unless it
        nm = it.name.to_s
        cnt = {item_count_expr}
        next if owned_only && cnt <= 0
        next if !q.empty? && !nm.downcase.include?(q) && !it.id.to_s.include?(q)
        entries << {{ 'id' => it.id, 'name' => nm, 'description' => it.description.to_s, 'count' => cnt, 'iconIndex' => 0 }}
      end
      return to_json({{ 'total' => entries.length, 'entries' => entries[0, 1000] }})
    when 'inventory.set'
      kind = p['kind'] || 'item'
      id = p['id'].to_i
      target = [0, p['count'].to_i].max
      pool = kind == 'weapon' ? $data_weapons : (kind == 'armor' ? $data_armors : $data_items)
      it = pool ? pool[id] : nil
      if it && $game_party
        r = set_item_count(kind, id, it, target)
        return to_json({{ 'ok' => true, 'count' => r['count'], 'requested' => r['requested'], 'clamped' => r['clamped'], 'fallbackUsed' => r['fallbackUsed'] }})
      end
      return to_json({{ 'ok' => true, 'count' => 0, 'requested' => target, 'clamped' => (target != 0), 'fallbackUsed' => false }})
    when 'inventory.unlockAll'
      kind = p['kind'] || 'item'
      target = [1, p['count'].to_i].max
      pool = kind == 'weapon' ? $data_weapons : (kind == 'armor' ? $data_armors : $data_items)
      (1...(pool ? pool.length : 0)).each do |id|
        it = pool[id]
        next unless it && it.name && !it.name.empty?
        cur = {item_count_expr}
        set_item_count(kind, id, it, target) if cur < target
      end
      return to_json({{ 'ok' => true }})
    when 'actors.list'
      p_ids = {{}}
      party_members.each {{ |pm| p_ids[pm.id] = true }}
      list = []
      (1...($data_actors ? $data_actors.length : 0)).each do |aid|
        next unless $data_actors[aid]
        a = $game_actors ? $game_actors[aid] : nil
        next unless a
        c_name = ($data_classes && a.respond_to?(:class_id) && $data_classes[a.class_id]) ? $data_classes[a.class_id].name.to_s : ''
        prof = (a.respond_to?(:actor) && a.actor && a.actor.respond_to?(:description)) ? a.actor.description.to_s : ''
        max_lv = a.respond_to?(:max_level) ? a.max_level.to_i : 99
        raw_pp = a.instance_variable_get(:@param_plus)
        pp = Array.new(8) {{ |idx| (raw_pp.is_a?(Array) && idx < raw_pp.length) ? raw_pp[idx].to_i : 0 }}
        st_list = []
        if a.respond_to?(:states)
          (a.states || []).each {{ |st| st_list << {{ 'id' => st.id, 'name' => st.name.to_s }} if st }} rescue nil
        end
        sk_list = []
        if a.respond_to?(:skills)
          (a.skills || []).each {{ |sk| sk_list << {{ 'id' => sk.id, 'name' => sk.name.to_s }} if sk }} rescue nil
        else
          raw_sk = a.instance_variable_get(:@skills)
          if raw_sk.is_a?(Array) && $data_skills
            raw_sk.each {{ |sid| sk = $data_skills[sid.to_i]; sk_list << {{ 'id' => sk.id, 'name' => sk.name.to_s }} if sk }}
          end
        end
        eq_list = []
        if a.respond_to?(:equips)
          eqs = (a.equips rescue []) || []
          slots = a.respond_to?(:equip_slots) ? ((a.equip_slots rescue []) || []) : []
          eqs.each_with_index do |eq, sidx|
            etype = sidx < slots.length ? slots[sidx].to_i : (sidx == 0 ? 0 : 1)
            kind = etype == 0 ? 'weapon' : 'armor'
            eq_list << {{ 'slotId' => sidx, 'kind' => kind, 'id' => (eq ? eq.id : 0), 'name' => (eq ? eq.name.to_s : '') }}
          end
        end
        list << {{
          'id' => a.id, 'name' => a.name.to_s, 'nickname' => (a.respond_to?(:nickname) ? a.nickname.to_s : ''),
          'profile' => prof, 'classId' => (a.respond_to?(:class_id) ? a.class_id : 1), 'className' => c_name,
          'inParty' => !!p_ids[a.id], 'level' => a.level, 'maxLevel' => max_lv, 'exp' => a.exp,
          'hp' => a.hp, 'maxHp' => mhp_of(a), 'mp' => mp_of(a), 'maxMp' => mmp_of(a),
          'tp' => (a.respond_to?(:tp) ? a.tp : 0), 'maxTp' => 100,
          'params' => [
            mhp_of(a), mmp_of(a), stat_of(a, :atk), stat_of(a, :def, :pdef),
            stat_of(a, :mat, :spi, :int), stat_of(a, :mdf, :mdef, :spi, :res),
            stat_of(a, :agi), stat_of(a, :luk)
          ],
          'paramPlus' => pp,
          'equips' => eq_list, 'states' => st_list, 'skills' => sk_list
        }}
      end
      return to_json(list)
    when 'actors.meta'
      map_pool = lambda do |arr|
        res = []
        (1...(arr ? arr.length : 0)).each {{ |i| res << {{ 'id' => i, 'name' => arr[i].name.to_s }} if arr[i] && arr[i].name }}
        res
      end
      return to_json({{
        'classes' => map_pool.call($data_classes),
        'states' => map_pool.call($data_states),
        'skills' => map_pool.call($data_skills),
        'weapons' => map_pool.call($data_weapons),
        'armors' => map_pool.call($data_armors)
      }})
    when 'actors.patch'
      aid = p['actorId'].to_i
      a = $game_actors ? $game_actors[aid] : nil
      if a
        a.name = p['name'].to_s if p.key?('name') && a.respond_to?(:name=)
        a.nickname = p['nickname'].to_s if p.key?('nickname') && a.respond_to?(:nickname=)
        if p.key?('profile') && a.respond_to?(:actor) && a.actor && a.actor.respond_to?(:description=)
          a.actor.description = p['profile'].to_s
        end
        if p.key?('classId') && a.respond_to?(:change_class)
          cid = p['classId'].to_i
          a.change_class(cid, true) if cid > 0 && (!a.respond_to?(:class_id) || a.class_id != cid)
        end
        if p.key?('inParty') && $game_party
          if p['inParty'] && $game_party.respond_to?(:add_actor)
            $game_party.add_actor(aid)
          elsif !p['inParty'] && $game_party.respond_to?(:remove_actor)
            $game_party.remove_actor(aid)
          end
        end
        a.hp = p['hp'].to_i if p.key?('hp')
        set_mp(a, p['mp'].to_i) if p.key?('mp')
        a.tp = p['tp'].to_i if p.key?('tp') && a.respond_to?(:tp=)
        if p.key?('level')
          lv = [1, p['level'].to_i].max
          if a.respond_to?(:change_level)
            a.change_level(lv, false)
          elsif a.respond_to?(:level=)
            a.level = lv
          end
        end
        if p.key?('exp')
          ev = [0, p['exp'].to_i].max
          if a.respond_to?(:change_exp)
            a.change_exp(ev, false)
          elsif a.respond_to?(:exp=)
            a.exp = ev
          end
        end
        if p['paramPlus'].is_a?(Array)
          raw_pp = a.instance_variable_get(:@param_plus)
          if raw_pp.is_a?(Array)
            p['paramPlus'].each_with_index {{ |val, idx| raw_pp[idx] = val.to_i if idx < raw_pp.length }}
            a.refresh if a.respond_to?(:refresh)
          end
        end
        if p['paramOffsets'].is_a?(Hash) && a.respond_to?(:add_param)
          p['paramOffsets'].each {{ |k, v| a.add_param(k.to_i, v.to_i) }}
          a.refresh if a.respond_to?(:refresh)
        end
        if p.key?('equipSlot') && p.key?('equipItemId')
          slot_id = p['equipSlot'].to_i
          item_id = p['equipItemId'].to_i
          slots = a.respond_to?(:equip_slots) ? ((a.equip_slots rescue []) || []) : []
          etype = slot_id < slots.length ? slots[slot_id].to_i : (slot_id == 0 ? 0 : 1)
          pool = etype == 0 ? $data_weapons : $data_armors
          item = (item_id > 0 && pool) ? pool[item_id] : nil
          if a.respond_to?(:force_change_equip)
            a.force_change_equip(slot_id, item)
          else
            raw_eq = a.instance_variable_get(:@equips)
            if raw_eq.is_a?(Array) && raw_eq[slot_id] && raw_eq[slot_id].respond_to?(:object=)
              raw_eq[slot_id].object = item
              a.refresh if a.respond_to?(:refresh)
            end
          end
        end
      end
      return to_json({{ 'ok' => true }})
    when 'actors.setSkill'
      a = $game_actors ? $game_actors[p['actorId'].to_i] : nil
      if a
        p['learned'] ? a.learn_skill(p['skillId'].to_i) : a.forget_skill(p['skillId'].to_i)
      end
      return to_json({{ 'ok' => true }})
    when 'actors.setState'
      a = $game_actors ? $game_actors[p['actorId'].to_i] : nil
      if a
        p['active'] ? a.add_state(p['stateId'].to_i) : a.remove_state(p['stateId'].to_i)
      end
      return to_json({{ 'ok' => true }})
    when 'switches.list'
      names = $data_system ? $data_system.switches : []
      q = (p['query'] || '').downcase
      has_vf = p.key?('valueFilter') && !p['valueFilter'].nil?
      vf = !!p['valueFilter']
      ids = p['ids'].is_a?(Array) ? p['ids'].map(&:to_i) : nil
      max_len = [names ? names.length : 0, $game_switches ? 1000 : 0].max
      entries = []
      (1...max_len).each do |i|
        next if ids && !ids.include?(i)
        nm = (names && names[i]) ? names[i].to_s : ''
        sv = !!$game_switches[i]
        next if has_vf && sv != vf
        if !q.empty?
          sv_txt = sv ? 'on true' : 'off false'
          next if !nm.downcase.include?(q) && !i.to_s.include?(q) && !sv_txt.include?(q)
        end
        entries << {{ 'id' => i, 'name' => nm, 'value' => sv }}
      end
      off = [(p['offset'] || 1).to_i - 1, 0].max
      lim = [(p['limit'] || 200).to_i, 1].max
      return to_json({{ 'total' => entries.length, 'entries' => entries[off, lim] || [] }})
    when 'switches.set'
      $game_switches[p['id'].to_i] = !!p['value'] if $game_switches
      return to_json({{ 'ok' => true }})
    when 'variables.list'
      names = $data_system ? $data_system.variables : []
      q = (p['query'] || '').downcase
      has_vf = p.key?('valueFilter') && !p['valueFilter'].nil? && p['valueFilter'].to_s != ''
      vf = p['valueFilter'].to_i
      ids = p['ids'].is_a?(Array) ? p['ids'].map(&:to_i) : nil
      max_len = [names ? names.length : 0, $game_variables ? 1000 : 0].max
      entries = []
      (1...max_len).each do |i|
        next if ids && !ids.include?(i)
        nm = (names && names[i]) ? names[i].to_s : ''
        vv = $game_variables[i]
        vv_norm = vv.nil? ? 0 : vv
        next if has_vf && vv_norm.to_i != vf
        next if !q.empty? && !nm.downcase.include?(q) && !i.to_s.include?(q) && !vv_norm.to_s.downcase.include?(q)
        entries << {{ 'id' => i, 'name' => nm, 'value' => vv_norm }}
      end
      off = [(p['offset'] || 1).to_i - 1, 0].max
      lim = [(p['limit'] || 200).to_i, 1].max
      return to_json({{ 'total' => entries.length, 'entries' => entries[off, lim] || [] }})
    when 'variables.set'
      if $game_variables
        raw_v = p['value']
        $game_variables[p['id'].to_i] = raw_v.is_a?(String) ? raw_v : raw_v.to_i
      end
      return to_json({{ 'ok' => true }})
    when 'selfSwitches.list'
      mid = p.key?('mapId') ? p['mapId'].to_i : ($game_map ? $game_map.map_id : 1)
      entries = []
      if $game_self_switches
        raw_ss = $game_self_switches.instance_variable_get(:@data)
        if raw_ss.is_a?(Hash)
          raw_ss.each do |k, v|
            next unless k.is_a?(Array) && k.length == 3
            next unless mid == 0 || k[0].to_i == mid
            entries << {{ 'mapId' => k[0].to_i, 'eventId' => k[1].to_i, 'key' => k[2].to_s, 'value' => !!v }}
          end
        end
      end
      return to_json({{ 'mapId' => mid, 'entries' => entries }})
    when 'selfSwitches.set'
      $game_self_switches[[p['mapId'].to_i, p['eventId'].to_i, p['key'].to_s]] = !!p['value'] if $game_self_switches
      return to_json({{ 'ok' => true }})
    when 'map.info'
      evs = []
      if $game_map && $game_map.events
        $game_map.events.each do |eid, ev|
          next unless ev
          d_ev = ev.instance_variable_get(:@event)
          evs << {{
            'id' => eid, 'name' => (d_ev ? d_ev.name.to_s : ''), 'note' => '',
            'x' => ev.x, 'y' => ev.y, 'pageCount' => (d_ev && d_ev.pages ? d_ev.pages.length : 0)
          }}
        end
      end
      maps_list = map_infos.keys.sort.map {{ |id| mi = map_infos[id]; {{ 'id' => id.to_i, 'name' => (mi && mi.respond_to?(:name) ? mi.name.to_s : ('Map #' + id.to_s)) }} }}
      return to_json({{
        'mapId' => ($game_map ? $game_map.map_id : 0),
        'mapName' => ($game_map ? map_name_of($game_map.map_id) : ''),
        'width' => ($game_map ? $game_map.width : 0), 'height' => ($game_map ? $game_map.height : 0),
        'playerX' => ($game_player ? $game_player.x : 0), 'playerY' => ($game_player ? $game_player.y : 0),
        'through' => @flags['through'], 'maps' => maps_list, 'events' => evs
      }})
    when 'map.eventDetail'
      eid = p['eventId'].to_i
      ev = $game_map && $game_map.events ? $game_map.events[eid] : nil
      d_ev = ev ? ev.instance_variable_get(:@event) : nil
      mid = $game_map ? $game_map.map_id : 1
      ss = {{}}
      ['A', 'B', 'C', 'D'].each {{ |lt| ss[lt] = $game_self_switches ? !!$game_self_switches[[mid, eid, lt]] : false }}
      pages = []
      if d_ev && d_ev.pages
        d_ev.pages.each_with_index do |pg, pi|
          pages << {{ 'pageIndex' => pi, 'conditions' => {{}}, 'commands' => decode_cmds(pg.list) }}
        end
      end
      return to_json({{ 'id' => eid, 'mapId' => mid, 'name' => (d_ev ? d_ev.name.to_s : ''), 'note' => '', 'x' => (ev ? ev.x : 0), 'y' => (ev ? ev.y : 0), 'selfSwitches' => ss, 'pages' => pages }})
    when 'map.teleport'
      if $game_player
        tmap = p.key?('mapId') ? p['mapId'].to_i : ($game_map ? $game_map.map_id : 1)
        tx = p['x'].to_i; ty = p['y'].to_i
        if $game_map && tmap == $game_map.map_id
          $game_player.moveto(tx, ty)
        elsif $game_player.respond_to?(:reserve_transfer)
          $game_player.reserve_transfer(tmap, tx, ty, 2)
        end
      end
      return to_json({{ 'ok' => true }})
    when 'map.toggleAllSelfSwitches'
      if $game_self_switches && $game_map && $game_map.events
        mid = $game_map.map_id
        val = !!p['value']
        $game_map.events.each_key {{ |eid| ['A', 'B', 'C', 'D'].each {{ |lt| $game_self_switches[[mid, eid, lt]] = val }} }}
      end
      return to_json({{ 'ok' => true }})
    when 'map.runEvent'
      ev = $game_map && $game_map.events ? $game_map.events[p['eventId'].to_i] : nil
      ev.start if ev && ev.respond_to?(:start)
      return to_json({{ 'ok' => true }})
    when 'commonEvents.list'
      ces = $data_common_events || []
      q = (p['query'] || '').downcase
      out = []
      (1...ces.length).each do |i|
        ce = ces[i]
        next unless ce
        nm = ce.name.to_s
        next if !q.empty? && !nm.downcase.include?(q) && !i.to_s.include?(q)
        out << {{ 'id' => i, 'name' => nm, 'trigger' => ce.trigger.to_i, 'switchId' => ce.switch_id.to_i, 'commandCount' => (ce.list ? ce.list.length : 0) }}
      end
      return to_json({{ 'total' => out.length, 'entries' => out }})
    when 'commonEvents.detail'
      ce = $data_common_events ? $data_common_events[p['id'].to_i] : nil
      return to_json({{ 'id' => p['id'].to_i, 'name' => (ce ? ce.name.to_s : ''), 'commands' => (ce ? decode_cmds(ce.list) : []) }})
    when 'commonEvents.run'
      cid = p['id'].to_i
      if $game_temp
        if $game_temp.respond_to?(:reserve_common_event)
          $game_temp.reserve_common_event(cid)
        elsif $game_temp.respond_to?(:common_event_id=)
          $game_temp.common_event_id = cid
        end
      end
      return to_json({{ 'ok' => true }})
    when 'data.snapshot'
      return to_json({{
        'sceneName' => ((defined?(SceneManager) && SceneManager.respond_to?(:scene) && SceneManager.scene) ? SceneManager.scene.class.name : ($scene ? $scene.class.name : '')),
        'mapName' => ($game_map ? map_name_of($game_map.map_id) : ''),
        'playTime' => 0, 'playTimeStr' => '',
        'contents' => {{ 'gold' => ($game_party ? $game_party.gold : 0), 'mapId' => ($game_map ? $game_map.map_id : 0) }},
        'globalInfo' => [], 'config' => {{}}
      }})
    when 'data.applyPatch'
      return to_json({{ 'ok' => true }})
    when 'lock.list'
      return to_json(@locks)
    when 'lock.set'
      rule = p['rule']
      if rule.is_a?(Hash) && rule['id']
        @locks.reject! {{ |l| l['id'] == rule['id'] }}
        @locks << rule
        apply_locks
      end
      return to_json({{ 'ok' => true }})
    when 'lock.remove'
      @locks.reject! {{ |l| l['id'] == p['id'] }}
      return to_json({{ 'ok' => true }})
    when 'battle.setFlags'
      @god_mode = !!p['godMode'] if p.key?('godMode')
      @no_encounter = !!p['noEncounter'] if p.key?('noEncounter')
      return to_json({{ 'godMode' => @god_mode, 'noEncounter' => @no_encounter }})
    when 'battle.action'
      act = p['action']
      if act == 'recoverParty'
        party_members.each {{ |a| a.recover_all if a.respond_to?(:recover_all) }}
      elsif act == 'partyHp1' || act == 'partyHp0'
        vhp = act == 'partyHp1' ? 1 : 0
        party_members.each {{ |a| a.hp = vhp }}
      elsif act == 'enemiesHp1' || act == 'enemiesHpMax'
        ($game_troop ? $game_troop.members : []).each {{ |e| e.hp = (act == 'enemiesHp1' ? 1 : mhp_of(e)) }}
      elsif act == 'win'
        code = 0; {battle_end_stmt}
      elsif act == 'escape'
        code = 1; {battle_end_stmt}
      elsif act == 'lose'
        code = 2; {battle_end_stmt}
      end
      return to_json({{ 'ok' => true }})
    when 'battle.enemies.list'
      return '[]' unless in_battle? && $game_troop
      list = []
      $game_troop.members.each_with_index do |e, idx|
        list << {{ 'index' => idx, 'enemyId' => e.id, 'name' => e.name, 'hp' => e.hp, 'maxHp' => mhp_of(e), 'mp' => mp_of(e), 'maxMp' => mmp_of(e), 'alive' => e.hp > 0 }}
      end
      return to_json(list)
    when 'battle.enemies.patch'
      e = $game_troop ? $game_troop.members[p['index'].to_i] : nil
      e.hp = p['hp'].to_i if e && p.key?('hp')
      return to_json({{ 'ok' => true }})
    when 'translation.configure'
      prev_enabled = @trans_enabled
      prev_capture = @trans_capture
      @trans_enabled = !!p['enabled'] if p.key?('enabled')
      @trans_capture = !!p['captureUntranslated'] if p.key?('captureUntranslated')
      if p.key?('maxCaptured')
        mc = p['maxCaptured'].to_i
        @trans_max_captured = mc > 100 ? mc : 2000
      end
      apply_lookahead_config(p, prev_enabled, prev_capture)
      apply_cjk_font(@trans_enabled)
      install_translation_hooks if @trans_enabled
      maybe_preload_current_map(false) if @trans_enabled
      sync_window_title
      refresh_open_windows if @trans_enabled
      return to_json({{
        'enabled' => @trans_enabled,
        'captureUntranslated' => @trans_capture,
        'lookaheadPreset' => @trans_lookahead_preset,
        'lookaheadDepth' => @trans_lookahead_depth,
        'lookaheadBranchPeek' => @trans_lookahead_branch_peek,
        'preloadScene' => @trans_preload_scene,
        'dictSize' => @trans_dict.length,
        'hitCount' => @trans_hits,
        'missCount' => @trans_misses,
        'capturedCount' => @trans_captured.length,
        'hooksInstalled' => @trans_hooked
      }})
    when 'translation.setEntries'
      tx_id = p['txId'].is_a?(String) ? p['txId'] : ''
      silent = !!p['silent']
      if p['abort']
        if @trans_staged && (tx_id.empty? || @trans_staged['tx_id'].empty? || @trans_staged['tx_id'] == tx_id)
          @trans_staged = nil
        end
        return to_json({{ 'ok' => true, 'aborted' => true, 'dictSize' => @trans_dict.length }})
      end
      incoming = p['entries'].is_a?(Hash) ? p['entries'] : {{}}
      if p['staged'] || p['commit']
        if p['replace']
          @trans_staged = {{
            'tx_id' => tx_id,
            'dict' => {{}},
            'num_tpl' => {{}},
            'outputs' => {{}}
          }}
        elsif @trans_staged.nil?
          raise 'translation.setEntries staged transaction not initialized'
        elsif @trans_staged['tx_id'] != tx_id
          raise 'translation.setEntries staged txId mismatch'
        end
        st_added = 0
        incoming.each do |tk, tv|
          if tk.is_a?(String) && tv.is_a?(String) && !tv.empty?
            uk = utf8_str(tk).gsub("\r\n", "\n").gsub("\r", "\n")
            uv = utf8_str(tv).gsub("\r\n", "\n").gsub("\r", "\n")
            next if single_junk_char?(uk)
            @trans_staged['dict'][uk] = uv
            register_num_template(uk, uv, @trans_staged['num_tpl'])
            @trans_staged['outputs'][uv] = true
            st_added += 1
          end
        end
        if p['commit']
          @trans_dict = @trans_staged['dict']
          @trans_num_tpl = @trans_staged['num_tpl']
          @trans_outputs = @trans_staged['outputs']
          @trans_staged = nil
          if @trans_enabled && !silent
            install_translation_hooks
            sync_window_title
            refresh_open_windows
          end
          return to_json({{ 'ok' => true, 'added' => st_added, 'committed' => true, 'dictSize' => @trans_dict.length }})
        end
        return to_json({{ 'ok' => true, 'added' => st_added, 'staged' => true, 'stagedSize' => @trans_staged['dict'].length, 'dictSize' => @trans_dict.length }})
      end
      if p['replace']
        @trans_staged = nil
        @trans_dict.clear
        @trans_num_tpl.clear
        @trans_outputs.clear
      end
      t_added = 0
      incoming.each do |tk, tv|
        if tk.is_a?(String) && tv.is_a?(String) && !tv.empty?
          uk = utf8_str(tk).gsub("\r\n", "\n").gsub("\r", "\n")
          uv = utf8_str(tv).gsub("\r\n", "\n").gsub("\r", "\n")
          next if single_junk_char?(uk)
          @trans_dict[uk] = uv
          register_num_template(uk, uv)
          @trans_outputs[uv] = true
          t_added += 1
        end
      end
      if @trans_enabled && !silent
        install_translation_hooks
        sync_window_title if t_added > 0
        refresh_open_windows if t_added > 0
      end
      return to_json({{ 'ok' => true, 'added' => t_added, 'dictSize' => @trans_dict.length }})
    when 'translation.pollCaptured'
      if @trans_enabled
        install_translation_hooks
        sync_window_title
        maybe_preload_current_map(false) if @trans_capture && @trans_preload_scene
      end
      lim = p['limit'] ? p['limit'].to_i : 100
      lim = 1 if lim < 1
      lim = 500 if lim > 500
      batch = @trans_captured.slice!(0, lim) || []
      batch.each {{ |it| @trans_captured_set.delete(it['original']) }}
      la_items = []
      la_replace = false
      if @trans_lookahead_dirty
        la_items = @trans_lookahead_queue
        @trans_lookahead_queue = []
        @trans_lookahead_dirty = false
        la_replace = true
      end
      pre_batch = []
      pre_reset = false
      if @trans_preload_reset_pending
        pre_reset = true
        @trans_preload_reset_pending = false
      end
      unless @trans_preload_queue.empty?
        pre_batch = @trans_preload_queue.slice!(0, 100) || []
      end
      return to_json({{
        'items' => batch,
        'remaining' => @trans_captured.length,
        'hitCount' => @trans_hits,
        'missCount' => @trans_misses,
        'dictSize' => @trans_dict.length,
        'lookaheadItems' => la_items,
        'lookaheadReplace' => la_replace,
        'preloadItems' => pre_batch,
        'preloadReset' => pre_reset,
        'recentContext' => @trans_recent_shown.dup
      }})
    when 'translation.extractRuntime'
      ext_items = []
      ext_seen = {{}}
      add_ext = lambda do |s, ctx|
        next unless s.is_a?(String) && ext_items.length < 15000
        tr = s.strip
        next if tr.empty? || tr =~ /\A\d+\z/
        unless ext_seen[s]
          ext_seen[s] = true
          ext_items << {{ 'original' => s, 'context' => ctx }}
        end
      end
      safe_cjk = lambda do |s|
        next false unless s.is_a?(String)
        t = s.strip
        next false if t.empty? || t.length > 2000 || t =~ /\A\d+\z/
        has_jp_cn = false
        t.each_codepoint do |cp|
          if (cp >= 0x3040 && cp <= 0x30FF) || (cp >= 0x3400 && cp <= 0x9FFF) || (cp >= 0xF900 && cp <= 0xFAFF)
            has_jp_cn = true
            break
          end
        end
        next false unless has_jp_cn
        low = t.downcase
        next false if low.start_with?('http://', 'https://', 'file://')
        next false if low =~ /\.(png|jpg|jpeg|bmp|ogg|wav|mp3|mid|rvdata2|rvdata|rxdata|rb)\z/
        true
      end
      extract_rb_lits = lambda do |src, ctx|
        next unless src.is_a?(String) && !src.empty?
        src.each_line do |ln|
          st_ln = ln.lstrip
          next if st_ln.start_with?('#')
          ln.scan(/"([^"\\]*(?:\\.[^"\\]*)*)"|'([^'\\]*(?:\\.[^'\\]*)*)'/) do |m1, m2|
            lit = m1 || m2
            add_ext.call(lit, ctx) if lit && safe_cjk.call(lit)
          end
        end
      end
      ext_cmds = lambda do |cmds, ctx|
        next unless cmds.is_a?(Array)
        i = 0
        while i < cmds.length
          c = cmds[i]
          if c
            code = c.respond_to?(:code) ? c.code : 0
            pr = c.respond_to?(:parameters) && c.parameters.is_a?(Array) ? c.parameters : []
            if code == 101
              add_ext.call(pr[4], ctx + ' speaker') if pr[4].is_a?(String)
            elsif code == 401
              lines = []
              while i < cmds.length && cmds[i] && cmds[i].respond_to?(:code) && cmds[i].code == 401
                lp = cmds[i].respond_to?(:parameters) && cmds[i].parameters.is_a?(Array) ? cmds[i].parameters : []
                lines << lp[0] if lp[0].is_a?(String)
                i += 1
              end
              add_ext.call(lines.join("\n"), ctx) if lines.length > 1
              lines.each {{ |ln| add_ext.call(ln, ctx) }}
              next
            elsif code == 102 && pr[0].is_a?(Array)
              pr[0].each {{ |ch| add_ext.call(ch, ctx + ' choice') }}
            elsif code == 405
              add_ext.call(pr[0], ctx)
            elsif code == 320
              add_ext.call(pr[1], ctx + ' change_actor_name') if pr[1].is_a?(String)
            elsif code == 324 || code == 325
              add_ext.call(pr[1], ctx) if pr[1].is_a?(String)
            elsif (code == 355 || code == 655) && pr[0].is_a?(String)
              extract_rb_lits.call(pr[0], ctx + ' script')
            end
          end
          i += 1
        end
      end
      if $data_system
        add_ext.call($data_system.game_title, 'System.game_title') if $data_system.respond_to?(:game_title)
        add_ext.call($data_system.currency_unit, 'System.currency_unit') if $data_system.respond_to?(:currency_unit)
        [:elements, :skill_types, :weapon_types, :armor_types].each do |sym|
          if $data_system.respond_to?(sym) && $data_system.send(sym).is_a?(Array)
            $data_system.send(sym).each {{ |s| add_ext.call(s, 'System.' + sym.to_s) }}
          end
        end
      end
      [['Actors', $data_actors], ['Classes', $data_classes], ['Skills', $data_skills], ['Items', $data_items], ['Weapons', $data_weapons], ['Armors', $data_armors], ['Enemies', $data_enemies], ['States', $data_states]].each do |pair|
        lbl, arr = pair[0], pair[1]
        next unless arr.is_a?(Array)
        arr.each_with_index do |row, idx|
          next unless row
          add_ext.call(row.name, lbl.to_s + ':' + idx.to_s + '.name') if row.respond_to?(:name)
          add_ext.call(row.description, lbl.to_s + ':' + idx.to_s + '.description') if row.respond_to?(:description)
          if row.respond_to?(:note) && row.note.is_a?(String)
            row.note.scan(/<[^:<>]+:([^<>]+)>/) {{ |nv| add_ext.call(nv[0].strip, lbl.to_s + ':' + idx.to_s + '.note') if safe_cjk.call(nv[0]) }}
          end
        end
      end
      if $data_common_events.is_a?(Array)
        $data_common_events.each_with_index do |ce, idx|
          ext_cmds.call(ce.list, 'CommonEvent:' + idx.to_s) if ce && ce.respond_to?(:list)
        end
      end
      if $data_troops.is_a?(Array)
        $data_troops.each_with_index do |trp, idx|
          if trp && trp.respond_to?(:pages) && trp.pages.is_a?(Array)
            trp.pages.each {{ |pg| ext_cmds.call(pg.list, 'Troop:' + idx.to_s) if pg && pg.respond_to?(:list) }}
          end
        end
      end
      if $data_mapinfos.is_a?(Hash) && Kernel.respond_to?(:load_data)
        $data_mapinfos.keys.sort.first(200).each do |mid|
          info = $data_mapinfos[mid]
          add_ext.call(info.name, 'MapInfo:' + mid.to_s) if info && info.respond_to?(:name)
          m_data = nil
          ['rvdata2', 'rvdata', 'rxdata'].each do |ext_name|
            begin
              m_data = load_data(sprintf('Data/Map%03d.%s', mid.to_i, ext_name))
              break if m_data
            rescue
            end
          end
          if m_data
            add_ext.call(m_data.display_name, 'Map:' + mid.to_s + '.display_name') if m_data.respond_to?(:display_name)
            if m_data.respond_to?(:events) && m_data.events.is_a?(Hash)
              m_data.events.each do |eid, ev|
                if ev && ev.respond_to?(:pages) && ev.pages.is_a?(Array)
                  ev.pages.each {{ |pg| ext_cmds.call(pg.list, 'Map:' + mid.to_s + '.E' + eid.to_s) if pg && pg.respond_to?(:list) }}
                end
              end
            end
          end
        end
      end
      if defined?($RGSS_SCRIPTS) && $RGSS_SCRIPTS.is_a?(Array) && defined?(Zlib::Inflate)
        $RGSS_SCRIPTS.each_with_index do |sc, sidx|
          break if ext_items.length >= 15000
          next unless sc.is_a?(Array)
          src_code = sc[3].is_a?(String) ? sc[3] : (sc[2].is_a?(String) ? (Zlib::Inflate.inflate(sc[2]) rescue '') : '')
          extract_rb_lits.call(src_code, 'Script:' + (sc[1] || sidx).to_s)
        end
      end
      @trans_captured.each {{ |it| add_ext.call(it['original'], it['context'] || 'captured') }}
      return to_json({{ 'items' => ext_items }})
    else
      return to_json({{ 'ok' => true }})
    end
  end

  def self.drain_rpc
    return unless respond_to?(:okm_poll_rpc, true) || Kernel.respond_to?(:okm_poll_rpc, true)
    while (pkt = okm_poll_rpc)
      sep1 = pkt.index('|')
      sep2 = sep1 ? pkt.index('|', sep1 + 1) : nil
      next unless sep1 && sep2
      tid = pkt[0, sep1].to_i
      method = pkt[(sep1 + 1)...sep2]
      params = pkt[(sep2 + 1)..-1]
      begin
        res = handle_rpc(method, params)
        okm_reply_rpc(tid, 1, res)
      rescue => err
        okm_reply_rpc(tid, 0, err.to_s)
      end
    end
  end
end

if defined?(Graphics) && !Graphics.respond_to?(:okm_orig_update)
  class << Graphics
    alias_method :okm_orig_update, :update
    def update
      OkmRgss.apply_locks
      OkmRgss.drain_rpc
      okm_orig_update
    end
  end
end
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_script_covers_xp_vx_vxace_and_mkxpz_lookahead_and_dialogue_hooks() {
        for variant in [
            RgssVariant::Xp,
            RgssVariant::Vx,
            RgssVariant::VxAce,
            RgssVariant::MkxpZ,
        ] {
            let script = build_bootstrap_script(variant, r"C:\okm\okm_hook_rgss.dll");
            assert!(script.contains("def self.walk_rgss_event_list"));
            assert!(script.contains("def self.capture_rgss_lookahead"));
            assert!(script.contains("def self.maybe_preload_current_map"));
            assert!(script.contains("def self.translate_xp_message_text"));
            assert!(script.contains("def self.fit_lines_to_count"));
            assert!(script.contains("def self.build_vx_translated_lines"));
            assert!(script.contains("def self.prune_captured_lines"));
            assert!(script.contains("def self.actor_object_id_safe"));
            assert!(script.contains("def self.custom_actor_name?"));
            assert!(script.contains("def self.actor_id_customized?"));
            assert!(script.contains("def self.has_translatable_chars?"));
            assert!(script.contains("def self.has_translatable_text_outside_escapes?"));
            assert!(script.contains("def self.known_translated_output?"));
            assert!(script.contains("def self.has_any_translated_output_line?"));
            assert!(script.contains("okm_orig_name_eq"));
            assert!(script.contains("okm_orig_actor_setup"));
            assert!(script.contains("okm_orig_actor_name"));
            assert!(script.contains("okm_orig_party_member_name"));
            assert!(script.contains("@in_draw_text_ex_translated"));
            assert!(
                !script.contains(".match?"),
                "Ruby 1.8/1.9 compatibility forbids String#match?"
            );
            assert!(script.contains("def self.rgss_message_busy_non_fiber?"));
            assert!(script.contains("okm_orig_xp_wm_refresh"));
            assert!(script.contains("okm_orig_xp_wm_terminate"));
            assert!(script.contains("$game_temp.message_text = tr_xp.dup"));
            assert!(script.contains("okm_orig_vx_start_message"));
            assert!(script.contains("okm_orig_vx_convert_special"));
            assert!(script.contains("okm_orig_all_text"));
            assert!(script.contains("okm_orig_cmd_101"));
            assert!(script.contains("okm_orig_cmd_102"));
            assert!(script.contains("okm_orig_gm_setup"));
            assert!(script.contains("'lookaheadItems' => la_items"));
            assert!(script.contains("'preloadItems' => pre_batch"));
            assert!(script.contains("'recentContext' => @trans_recent_shown.dup"));
            assert!(script.contains("silent = !!p['silent']"));
            assert!(
                script.matches("if @trans_enabled && !silent").count() >= 2,
                "both staged commit and incremental translation.setEntries must respect silent flag"
            );
            assert!(!script.contains(".to_h"), "Ruby 1.8 compatibility forbids Hash#to_h");
            assert!(
                !script.contains(".each_with_index.map"),
                "Ruby 1.8.1 (RGSS1/2) forbids blockless each_with_index enumerator chaining"
            );
            assert!(
                !script.contains("{{"),
                "Unescaped Rust format brace leaked into Ruby script"
            );
            // Verify balanced Ruby block opener/closer structure across the entire generated script.
            let mut depth: i32 = 0;
            for raw_line in script.lines() {
                let code = raw_line.trim();
                if code.is_empty() || code.starts_with('#') {
                    continue;
                }
                let starts_block = code.starts_with("module ")
                    || code.starts_with("def ")
                    || code.starts_with("class ")
                    || code.starts_with("if ")
                    || code.starts_with("unless ")
                    || code.starts_with("while ")
                    || code.starts_with("case ")
                    || code.starts_with("begin")
                    || code.contains(" do |")
                    || code.ends_with(" do")
                    || code.contains(" = if ");
                let ends_block = code == "end" || code.starts_with("end ");
                if starts_block && !code.ends_with(" end") {
                    depth += 1;
                }
                if ends_block {
                    depth -= 1;
                    assert!(depth >= 0, "Ruby block underflow near: {code}");
                }
            }
            assert_eq!(depth, 0, "Unbalanced Ruby module/def/if/do/end nesting in generated script (depth={depth})");
        }
        let xp_script = build_bootstrap_script(RgssVariant::Xp, "");
        assert!(xp_script.contains("@is_rgss_xp = true"));
        let vx_script = build_bootstrap_script(RgssVariant::Vx, "");
        assert!(vx_script.contains("@is_rgss_vx = true"));
        let ace_script = build_bootstrap_script(RgssVariant::VxAce, "");
        assert!(ace_script.contains("@is_rgss_xp = false"));
        assert!(ace_script.contains("@is_rgss_vx = false"));
    }
}
