//! Rig 集成测试

use crate::llm::tool::get_tools;

#[test]
fn test_get_rig_tools() {
    // 测试能否获取 Rig 工具列表
    let tools = get_tools();
    
    // 16 个暴露给模型的内置工具：旁白走 assistant 流式正文，角色对白通过 add_dialogue 独立记录
    assert_eq!(tools.len(), 16, "应该有 16 个 Rig 工具，实际有 {} 个", tools.len());
    
    // 验证工具名称
    let tool_names: Vec<String> = tools.iter().map(|t| t.name()).collect();
    
    // 检查一些关键工具是否存在
    assert!(tool_names.contains(&"add_item".to_string()), "应该有 add_item 工具");
    assert!(tool_names.contains(&"remove_item".to_string()), "应该有 remove_item 工具");
    assert!(tool_names.contains(&"has_item".to_string()), "应该有 has_item 工具");
    assert!(tool_names.contains(&"add_numeric_stat".to_string()), "应该有 add_numeric_stat 工具");
    assert!(tool_names.contains(&"add_to_stat".to_string()), "应该有 add_to_stat 工具");
    assert!(tool_names.contains(&"list_inventory".to_string()), "应该有 list_inventory 工具");
    assert!(tool_names.contains(&"add_dialogue".to_string()), "角色对白应通过 add_dialogue 工具记录");
    
    println!("✓ Rig 工具列表测试通过");
    println!("  工具数量：{}", tools.len());
    println!("  工具名称：{:?}", tool_names);
}

#[test]
fn test_tool_definition() {
    // 测试工具定义是否正确
    let tools = get_tools();
    
    for tool in &tools {
        let name = tool.name();
        // 验证工具名称不为空
        assert!(!name.is_empty(), "工具名称不能为空");
        
        println!("✓ 工具 '{}' 已注册", name);
    }
}
