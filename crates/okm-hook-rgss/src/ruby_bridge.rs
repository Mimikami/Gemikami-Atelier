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
  @started = Time.now
  @dll_path = '{dll_escaped}'
  @reply_api = nil
  begin
    if defined?(Win32API) && !@dll_path.empty?
      @reply_api = Win32API.new(@dll_path, 'okm_rgss_reply_win32', 'llpl', 'l')
    end
  rescue Exception
    @reply_api = nil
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
    params_json = [hex_params.to_s].pack('H*')
    begin
      res = handle_rpc(method.to_s, params_json)
      send_reply(tid, 1, res)
    rescue => err
      send_reply(tid, 0, err.to_s)
    end
  end

  def self.utf8_str(s)
    str = s.to_s
    if defined?(Encoding) && str.respond_to?(:encode)
      begin
        return str.encoding == Encoding::UTF_8 ? str : str.encode(Encoding::UTF_8)
      rescue Exception
        return str.dup.force_encoding(Encoding::UTF_8) rescue str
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
    out = ''
    len = s.length
    while i < len
      c = s[i, 1]
      if c == '"'
        return [out, i + 1]
      elsif c == '\\'
        nxt = s[i + 1, 1]
        case nxt
        when 'n' then out << "\n"
        when 'r' then out << "\r"
        when 't' then out << "\t"
        else out << nxt.to_s
        end
        i += 2
      else
        out << c
        i += 1
      end
    end
    [out, i]
  end

  def self.party_members
    return [] unless $game_party
    {party_members_expr}
  end

  def self.in_battle?
    {in_battle_expr}
  end

  def self.apply_locks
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
          delta = nxt - cur
          if delta != 0
            {gain_item_stmt}
          end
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
        cur = {item_count_expr}
        delta = target - cur
        {gain_item_stmt}
      end
      return to_json({{ 'ok' => true }})
    when 'inventory.unlockAll'
      kind = p['kind'] || 'item'
      target = [1, p['count'].to_i].max
      pool = kind == 'weapon' ? $data_weapons : (kind == 'armor' ? $data_armors : $data_items)
      (1...(pool ? pool.length : 0)).each do |id|
        it = pool[id]
        next unless it && it.name && !it.name.empty?
        cur = {item_count_expr}
        delta = target - cur
        if delta > 0
          {gain_item_stmt}
        end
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
      return to_json({{ 'total' => entries.length, 'entries' => entries[0, 200] }})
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
      return to_json({{ 'total' => entries.length, 'entries' => entries[0, 200] }})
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
